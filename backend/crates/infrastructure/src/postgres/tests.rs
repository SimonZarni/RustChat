use super::*;

use rustchat_application::ports::{
    CreateUserOutcome, EncryptedSecret, MfaRepository, NewSession, NewUser, SessionRepository,
    TokenDigest, UserRepository,
};
use rustchat_domain::identity::{Session, SessionId, UserId, Username};
use sqlx::PgPool;
use time::Duration as TimeDuration;
use time::OffsetDateTime;
use uuid::Uuid;

fn now() -> OffsetDateTime {
    // Truncate to microseconds, the precision PostgreSQL stores.
    let t = OffsetDateTime::now_utc();
    t.replace_nanosecond((t.nanosecond() / 1000) * 1000)
        .unwrap()
}

async fn add_user(users: &PgUserRepository, name: &str) -> NewUser {
    let user = NewUser {
        id: UserId::new(),
        username: Username::parse(name).unwrap(),
        email: None,
        password_hash: "$argon2id$placeholder".into(),
        created_at: now(),
    };
    let outcome = users
        .create(NewUser {
            id: user.id,
            username: user.username.clone(),
            email: user.email.clone(),
            password_hash: user.password_hash.clone(),
            created_at: user.created_at,
        })
        .await
        .unwrap();
    assert_eq!(outcome, CreateUserOutcome::Created);
    user
}

fn new_session(user_id: UserId, byte: u8, ttl: TimeDuration) -> NewSession {
    let created_at = now();
    NewSession {
        session: Session {
            id: SessionId::new(),
            user_id,
            created_at,
            expires_at: created_at + ttl,
        },
        token_digest: TokenDigest([byte; 32]),
    }
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn create_and_find_user(pool: PgPool) {
    let users = PgUserRepository::new(pool);
    let created = add_user(&users, "alice").await;
    let found = users
        .find_credentials(&Username::parse("ALICE").unwrap())
        .await
        .unwrap()
        .expect("user should exist");
    assert_eq!(found.user.id, created.id);
    assert_eq!(found.password_hash, created.password_hash);
    assert!(
        users
            .find_credentials(&Username::parse("nobody").unwrap())
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn duplicate_username_is_rejected_by_the_database(pool: PgPool) {
    let users = PgUserRepository::new(pool);
    add_user(&users, "alice").await;
    let outcome = users
        .create(NewUser {
            id: UserId::new(),
            username: Username::parse("Alice").unwrap(),
            email: None,
            password_hash: "x".into(),
            created_at: now(),
        })
        .await
        .unwrap();
    assert_eq!(outcome, CreateUserOutcome::UsernameTaken);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn schema_rejects_unnormalized_usernames(pool: PgPool) {
    let result = sqlx::query(
        "INSERT INTO users (id, username, password_hash, created_at) \
             VALUES ($1, 'Mixed_Case', 'x', now())",
    )
    .bind(Uuid::now_v7())
    .execute(&pool)
    .await;
    assert!(result.is_err(), "CHECK constraint must reject upper case");
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn session_lifecycle(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let sessions = PgSessionRepository::new(pool);
    let alice = add_user(&users, "alice").await;
    let new = new_session(alice.id, 7, TimeDuration::hours(1));
    let (id, digest) = (new.session.id, new.token_digest);
    sessions.insert(new).await.unwrap();

    let found = sessions
        .find_active(&digest, now())
        .await
        .unwrap()
        .expect("active session");
    assert_eq!(found.session.id, id);
    assert_eq!(found.user.id, alice.id);
    assert_eq!(found.user.username.as_str(), "alice");

    assert!(sessions.revoke(alice.id, id, now()).await.unwrap());
    assert!(
        sessions
            .find_active(&digest, now())
            .await
            .unwrap()
            .is_none()
    );
    assert!(!sessions.revoke(alice.id, id, now()).await.unwrap());
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn expired_sessions_are_not_active(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let sessions = PgSessionRepository::new(pool);
    let alice = add_user(&users, "alice").await;
    let new = new_session(alice.id, 9, TimeDuration::hours(1));
    let (digest, expires_at) = (new.token_digest, new.session.expires_at);
    sessions.insert(new).await.unwrap();

    assert!(
        sessions
            .find_active(&digest, expires_at - TimeDuration::seconds(1))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        sessions
            .find_active(&digest, expires_at)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        sessions
            .list_active(alice.id, expires_at)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn revoke_is_scoped_to_the_owner(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let sessions = PgSessionRepository::new(pool);
    let alice = add_user(&users, "alice").await;
    let bobby = add_user(&users, "bobby").await;
    let new = new_session(alice.id, 3, TimeDuration::hours(1));
    let (id, digest) = (new.session.id, new.token_digest);
    sessions.insert(new).await.unwrap();

    assert!(!sessions.revoke(bobby.id, id, now()).await.unwrap());
    assert!(
        sessions
            .find_active(&digest, now())
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn list_active_only_returns_own_live_sessions(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let sessions = PgSessionRepository::new(pool);
    let alice = add_user(&users, "alice").await;
    let bobby = add_user(&users, "bobby").await;
    let revoked = new_session(alice.id, 1, TimeDuration::hours(1));
    let revoked_id = revoked.session.id;
    sessions.insert(revoked).await.unwrap();
    sessions
        .insert(new_session(alice.id, 2, TimeDuration::hours(1)))
        .await
        .unwrap();
    sessions
        .insert(new_session(bobby.id, 4, TimeDuration::hours(1)))
        .await
        .unwrap();
    sessions.revoke(alice.id, revoked_id, now()).await.unwrap();

    let listed = sessions.list_active(alice.id, now()).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].user_id, alice.id);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn duplicate_token_digest_is_rejected(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let sessions = PgSessionRepository::new(pool);
    let alice = add_user(&users, "alice").await;
    sessions
        .insert(new_session(alice.id, 5, TimeDuration::hours(1)))
        .await
        .unwrap();
    let again = sessions
        .insert(new_session(alice.id, 5, TimeDuration::hours(1)))
        .await;
    assert!(again.is_err());
}

fn sealed(byte: u8) -> EncryptedSecret {
    EncryptedSecret {
        ciphertext: vec![byte; 36],
        nonce: [byte; 12],
    }
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn totp_enrolment_confirms_once_and_never_replaces_a_confirmed_secret(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let mfa = PgMfaRepository::new(pool);
    let alice = add_user(&users, "alice").await;

    assert!(mfa.totp(alice.id).await.unwrap().is_none());
    assert!(mfa.begin_totp(alice.id, &sealed(1), now()).await.unwrap());
    // A pending secret can be restarted.
    assert!(mfa.begin_totp(alice.id, &sealed(2), now()).await.unwrap());
    let pending = mfa.totp(alice.id).await.unwrap().unwrap();
    assert_eq!(pending.secret, sealed(2));
    assert!(!pending.confirmed);
    // An unconfirmed secret cannot be used for a step.
    assert!(!mfa.use_totp_step(alice.id, 10).await.unwrap());

    let digests = [TokenDigest([1; 32]), TokenDigest([2; 32])];
    assert!(
        mfa.confirm_totp(alice.id, 10, &digests, now())
            .await
            .unwrap()
    );
    assert!(
        !mfa.confirm_totp(alice.id, 11, &digests, now())
            .await
            .unwrap()
    );
    assert!(!mfa.begin_totp(alice.id, &sealed(3), now()).await.unwrap());
    let confirmed = mfa.totp(alice.id).await.unwrap().unwrap();
    assert!(confirmed.confirmed);
    assert_eq!(
        confirmed.secret,
        sealed(2),
        "the confirmed secret is untouched"
    );
    assert_eq!(confirmed.last_used_step, Some(10));
    assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 2);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn a_totp_step_and_a_recovery_code_are_accepted_once(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let mfa = PgMfaRepository::new(pool);
    let alice = add_user(&users, "alice").await;
    let bobby = add_user(&users, "bobby").await;
    mfa.begin_totp(alice.id, &sealed(1), now()).await.unwrap();
    mfa.confirm_totp(alice.id, 10, &[TokenDigest([9; 32])], now())
        .await
        .unwrap();

    for (step, accepted) in [(10, false), (9, false), (11, true), (11, false), (12, true)] {
        assert_eq!(
            mfa.use_totp_step(alice.id, step).await.unwrap(),
            accepted,
            "step {step}"
        );
    }
    assert!(
        !mfa.use_totp_step(bobby.id, 50).await.unwrap(),
        "no secret, no step"
    );

    assert!(
        !mfa.use_recovery_code(bobby.id, &TokenDigest([9; 32]), now())
            .await
            .unwrap()
    );
    assert!(
        mfa.use_recovery_code(alice.id, &TokenDigest([9; 32]), now())
            .await
            .unwrap()
    );
    assert!(
        !mfa.use_recovery_code(alice.id, &TokenDigest([9; 32]), now())
            .await
            .unwrap()
    );
    assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 0);

    mfa.replace_recovery_codes(alice.id, &[TokenDigest([5; 32])], now())
        .await
        .unwrap();
    assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 1);
    mfa.disable_totp(alice.id).await.unwrap();
    assert!(mfa.totp(alice.id).await.unwrap().is_none());
    assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 0);
}

#[sqlx::test(migrator = "crate::MIGRATOR")]
async fn challenges_allow_limited_attempts_expire_and_need_an_active_user(pool: PgPool) {
    let users = PgUserRepository::new(pool.clone());
    let mfa = PgMfaRepository::new(pool.clone());
    let alice = add_user(&users, "alice").await;
    let digest = TokenDigest([3; 32]);
    let start = now();
    mfa.create_challenge(alice.id, digest, start, start + TimeDuration::minutes(5))
        .await
        .unwrap();

    for attempt in 1..=3 {
        let user = mfa.attempt_challenge(&digest, start, 3).await.unwrap();
        assert_eq!(
            user.map(|u| u.username.as_str().to_owned()).as_deref(),
            Some("alice"),
            "attempt {attempt}"
        );
    }
    assert!(
        mfa.attempt_challenge(&digest, start, 3)
            .await
            .unwrap()
            .is_none(),
        "attempts spent"
    );

    let fresh = TokenDigest([4; 32]);
    mfa.create_challenge(alice.id, fresh, start, start + TimeDuration::minutes(5))
        .await
        .unwrap();
    assert!(
        mfa.attempt_challenge(&fresh, start + TimeDuration::minutes(5), 3)
            .await
            .unwrap()
            .is_none(),
        "expired"
    );
    assert!(
        mfa.attempt_challenge(&TokenDigest([8; 32]), start, 3)
            .await
            .unwrap()
            .is_none()
    );

    // A suspended user's challenge no longer works.
    sqlx::query("UPDATE users SET suspended_at = now() WHERE id = $1")
        .bind(alice.id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    mfa.create_challenge(
        alice.id,
        TokenDigest([5; 32]),
        start,
        start + TimeDuration::minutes(5),
    )
    .await
    .unwrap();
    assert!(
        mfa.attempt_challenge(&TokenDigest([5; 32]), start, 3)
            .await
            .unwrap()
            .is_none()
    );

    mfa.delete_challenge(&TokenDigest([5; 32])).await.unwrap();
}
