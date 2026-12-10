mod email;
mod mfa;
mod rate_limits;

use super::*;
use crate::{
    ports::RateLimitRule,
    testing::{FakeTotp, Harness, generous_limits},
};
use std::net::Ipv4Addr;

const PASSWORD: &str = "correct horse battery";
const IP: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));
const OTHER_IP: IpAddr = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9));

fn rule(max: u32) -> RateLimitRule {
    RateLimitRule {
        max,
        window: Duration::minutes(15),
    }
}

fn limits(login_ip: u32, login_user: u32, register_ip: u32) -> RateLimitConfig {
    RateLimitConfig {
        login_per_ip: rule(login_ip),
        login_failures_per_user: rule(login_user),
        register_per_ip: rule(register_ip),
    }
}

async fn logged_in(h: &Harness) -> LoginResult {
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap()
}

#[tokio::test]
async fn session_ends_after_the_idle_timeout() {
    let h = Harness::new(RegistrationPolicy::Open);
    let idle = SessionLifecycle::default().idle_timeout;
    let login = logged_in(&h).await;

    h.clock.advance(idle - Duration::seconds(1));
    assert!(h.auth.authenticate(&login.token).await.is_ok());
    h.clock.advance(Duration::seconds(1));
    assert!(matches!(
        h.auth.authenticate(&login.token).await,
        Err(AppError::Unauthenticated)
    ));
    assert!(matches!(
        h.auth.authenticate_request(&login.token).await,
        Err(AppError::Unauthenticated)
    ));
}

#[tokio::test]
async fn requests_record_activity_so_an_active_session_is_not_idle() {
    let h = Harness::new(RegistrationPolicy::Open).with_lifecycle(SessionLifecycle {
        // Rotation is exercised separately; keep this token stable.
        rotation_interval: Duration::days(365),
        ..SessionLifecycle::default()
    });
    let idle = SessionLifecycle::default().idle_timeout;
    let login = logged_in(&h).await;

    for _ in 0..3 {
        h.clock.advance(idle - Duration::hours(1));
        h.auth.authenticate_request(&login.token).await.unwrap();
    }
    // Three idle-timeout-sized gaps have passed, but each one was bridged by a request.
    assert!(h.auth.authenticate(&login.token).await.is_ok());
    // Without further activity the session still ends.
    h.clock.advance(idle);
    assert!(h.auth.authenticate(&login.token).await.is_err());
}

#[tokio::test]
async fn token_rotates_when_due_and_the_old_one_works_only_briefly() {
    let h = Harness::new(RegistrationPolicy::Open);
    let life = SessionLifecycle::default();
    let login = logged_in(&h).await;

    // Not due yet: no replacement token.
    h.clock
        .advance(life.rotation_interval - Duration::seconds(1));
    let early = h.auth.authenticate_request(&login.token).await.unwrap();
    assert!(early.rotated_token.is_none());

    h.clock.advance(Duration::seconds(1));
    let rotated = h.auth.authenticate_request(&login.token).await.unwrap();
    let new_token = rotated.rotated_token.expect("token due for rotation");
    assert_ne!(new_token, login.token);
    assert_eq!(rotated.context.session_id, login.session.id);

    // The replacement works and is not rotated again immediately.
    let again = h.auth.authenticate_request(&new_token).await.unwrap();
    assert!(again.rotated_token.is_none());
    assert_eq!(again.context.session_id, login.session.id);

    // The previous token survives only for the grace period, and never rotates again.
    h.clock.advance(life.rotation_grace - Duration::seconds(1));
    let in_flight = h.auth.authenticate_request(&login.token).await.unwrap();
    assert!(in_flight.rotated_token.is_none());
    h.clock.advance(Duration::seconds(1));
    assert!(matches!(
        h.auth.authenticate(&login.token).await,
        Err(AppError::Unauthenticated)
    ));
    assert!(h.auth.authenticate(&new_token).await.is_ok());
}

#[tokio::test]
async fn passive_authentication_neither_rotates_nor_records_activity() {
    let h = Harness::new(RegistrationPolicy::Open);
    let life = SessionLifecycle::default();
    let login = logged_in(&h).await;
    h.clock.advance(life.rotation_interval + Duration::hours(1));
    h.auth.authenticate(&login.token).await.unwrap();
    // The request path still sees the rotation as due, because the passive call did nothing.
    let request = h.auth.authenticate_request(&login.token).await.unwrap();
    assert!(request.rotated_token.is_some());
}

async fn registered_with_email(h: &Harness, email: &str) -> AuthContext {
    h.auth
        .register_with_email(IP, "alice", Some(email), PASSWORD.into())
        .await
        .unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    h.auth.authenticate(&login.token).await.unwrap()
}

/// Register, sign in and enable TOTP; returns the principal and the recovery codes.
async fn with_totp(h: &Harness) -> (AuthContext, Vec<String>) {
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let auth = h.auth.authenticate(&login.token).await.unwrap();
    h.auth
        .begin_totp_enrollment(&auth, IP, PASSWORD.into())
        .await
        .unwrap();
    let code = FakeTotp::code_at(h.clock.now());
    let codes = h.auth.confirm_totp_enrollment(&auth, &code).await.unwrap();
    // Enrolment used this time step; later codes must come from a newer one.
    h.clock.advance(Duration::seconds(30));
    (auth, codes)
}

async fn challenge_for(h: &Harness) -> String {
    match h
        .auth
        .login_step(IP, "alice", PASSWORD.into())
        .await
        .unwrap()
    {
        LoginOutcome::MfaRequired { challenge } => challenge,
        LoginOutcome::Session(_) => panic!("a second factor should be required"),
    }
}

#[tokio::test]
async fn register_then_login_then_authenticate() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "Alice", PASSWORD.into()).await.unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let ctx = h.auth.authenticate(&login.token).await.unwrap();
    assert_eq!(ctx.user.username.as_str(), "alice");
    assert_eq!(ctx.session_id, login.session.id);
}

#[tokio::test]
async fn register_rejects_duplicate_username_case_insensitively() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let err = h
        .auth
        .register(IP, "ALICE", PASSWORD.into())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::UsernameTaken));
}

#[tokio::test]
async fn register_validates_input() {
    let h = Harness::new(RegistrationPolicy::Open);
    assert!(matches!(
        h.auth.register(IP, "a", PASSWORD.into()).await,
        Err(AppError::InvalidUsername(_))
    ));
    assert!(matches!(
        h.auth.register(IP, "alice", "short".into()).await,
        Err(AppError::InvalidPassword(_))
    ));
}

#[tokio::test]
async fn register_is_refused_when_closed() {
    let h = Harness::new(RegistrationPolicy::Closed);
    let err = h
        .auth
        .register(IP, "alice", PASSWORD.into())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::RegistrationClosed));
}

#[tokio::test]
async fn wrong_password_and_unknown_user_are_indistinguishable() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let wrong = h
        .auth
        .login(IP, "alice", "wrong password!!".into())
        .await
        .unwrap_err();
    let unknown = h
        .auth
        .login(IP, "nobody", PASSWORD.into())
        .await
        .unwrap_err();
    let malformed = h
        .auth
        .login(IP, "bad name!", PASSWORD.into())
        .await
        .unwrap_err();
    for err in [wrong, unknown, malformed] {
        assert!(matches!(err, AppError::InvalidCredentials));
    }
}

#[tokio::test]
async fn unknown_user_login_still_spends_hashing_effort() {
    let h = Harness::new(RegistrationPolicy::Open);
    let _ = h.auth.login(IP, "nobody", PASSWORD.into()).await;
    assert_eq!(h.hasher.dummy_verifications(), 1);
}

#[tokio::test]
async fn each_login_issues_a_distinct_session_and_token() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let a = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let b = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    assert_ne!(a.token, b.token);
    assert_ne!(a.session.id, b.session.id);
}

#[tokio::test]
async fn unknown_token_is_unauthenticated() {
    let h = Harness::new(RegistrationPolicy::Open);
    assert!(matches!(
        h.auth.authenticate("nope").await,
        Err(AppError::Unauthenticated)
    ));
}

#[tokio::test]
async fn session_expires_after_ttl() {
    // This test is about the absolute lifetime, so keep the idle timeout out of the way.
    let h = Harness::new(RegistrationPolicy::Open).with_lifecycle(SessionLifecycle {
        idle_timeout: Duration::days(365),
        ..SessionLifecycle::default()
    });
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    h.clock.advance(h.ttl - Duration::seconds(1));
    assert!(h.auth.authenticate(&login.token).await.is_ok());
    h.clock.advance(Duration::seconds(1));
    assert!(matches!(
        h.auth.authenticate(&login.token).await,
        Err(AppError::Unauthenticated)
    ));
}

#[tokio::test]
async fn logout_revokes_only_the_current_session() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let a = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let b = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let ctx_a = h.auth.authenticate(&a.token).await.unwrap();
    h.auth.logout(&ctx_a).await.unwrap();
    assert!(h.auth.authenticate(&a.token).await.is_err());
    assert!(h.auth.authenticate(&b.token).await.is_ok());
}

#[tokio::test]
async fn sessions_can_be_listed_and_revoked() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let a = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let b = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let ctx_a = h.auth.authenticate(&a.token).await.unwrap();

    let listed = h.auth.list_sessions(&ctx_a).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed.iter().filter(|s| s.is_current).count(), 1);

    h.auth.revoke_session(&ctx_a, b.session.id).await.unwrap();
    assert!(h.auth.authenticate(&b.token).await.is_err());
    assert!(matches!(
        h.auth.revoke_session(&ctx_a, b.session.id).await,
        Err(AppError::NotFound)
    ));
}

#[tokio::test]
async fn deactivation_revokes_sessions_and_a_new_login_reactivates_the_account() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let first = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let second = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let ctx = h.auth.authenticate(&first.token).await.unwrap();
    h.auth
        .deactivate_account(&ctx, IP, PASSWORD.into())
        .await
        .unwrap();
    assert!(h.auth.authenticate(&first.token).await.is_err());
    assert!(h.auth.authenticate(&second.token).await.is_err());
    let reactivated = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    assert!(h.auth.authenticate(&reactivated.token).await.is_ok());
    assert!(h.auth.authenticate(&first.token).await.is_err());
}

#[tokio::test]
async fn deletion_revokes_sessions_and_prevents_future_login() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let ctx = h.auth.authenticate(&login.token).await.unwrap();
    h.auth
        .delete_account(&ctx, IP, PASSWORD.into())
        .await
        .unwrap();
    assert!(h.auth.authenticate(&login.token).await.is_err());
    assert!(matches!(
        h.auth.login(IP, "alice", PASSWORD.into()).await,
        Err(AppError::InvalidCredentials)
    ));
}

#[tokio::test]
async fn a_user_cannot_revoke_another_users_session() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    h.auth.register(IP, "bobby", PASSWORD.into()).await.unwrap();
    let alice = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let bob = h.auth.login(IP, "bobby", PASSWORD.into()).await.unwrap();
    let ctx_bob = h.auth.authenticate(&bob.token).await.unwrap();

    let err = h
        .auth
        .revoke_session(&ctx_bob, alice.session.id)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::NotFound));
    assert!(h.auth.authenticate(&alice.token).await.is_ok());
}

// ---- rate limiting ----
