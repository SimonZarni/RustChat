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

#[tokio::test]
async fn registration_with_an_email_sends_a_verification_link_that_works_once() {
    let h = Harness::new(RegistrationPolicy::Open);
    let auth = registered_with_email(&h, "Alice@Example.test").await;

    let status = h.auth.email_status(auth.user.id).await.unwrap();
    assert_eq!(status.address.unwrap().as_str(), "alice@example.test");
    assert!(!status.verified);
    let token = h.emails.last_token_for("alice@example.test").unwrap();

    h.auth.verify_email(IP, &token).await.unwrap();
    assert!(h.auth.email_status(auth.user.id).await.unwrap().verified);
    assert!(matches!(
        h.auth.verify_email(IP, &token).await,
        Err(AppError::InvalidAccountToken)
    ));
}

#[tokio::test]
async fn a_verification_link_expires_after_a_day() {
    let h = Harness::new(RegistrationPolicy::Open);
    let auth = registered_with_email(&h, "alice@example.test").await;
    let token = h.emails.last_token_for("alice@example.test").unwrap();

    h.clock.advance(Duration::hours(24));
    assert!(matches!(
        h.auth.verify_email(IP, &token).await,
        Err(AppError::InvalidAccountToken)
    ));
    assert!(!h.auth.email_status(auth.user.id).await.unwrap().verified);
}

#[tokio::test]
async fn changing_the_email_needs_the_password_and_resets_verification() {
    let h = Harness::new(RegistrationPolicy::Open);
    let auth = registered_with_email(&h, "old@example.test").await;
    let old = h.emails.last_token_for("old@example.test").unwrap();
    h.auth.verify_email(IP, &old).await.unwrap();

    assert!(matches!(
        h.auth
            .set_email(
                &auth,
                IP,
                "wrong password!!".into(),
                Some("new@example.test")
            )
            .await,
        Err(AppError::InvalidCredentials)
    ));
    assert!(h.auth.email_status(auth.user.id).await.unwrap().verified);

    let status = h
        .auth
        .set_email(&auth, IP, PASSWORD.into(), Some("new@example.test"))
        .await
        .unwrap();
    assert_eq!(status.address.unwrap().as_str(), "new@example.test");
    assert!(!status.verified);
    assert!(h.emails.last_token_for("new@example.test").is_some());
}

#[tokio::test]
async fn resend_is_limited_to_three_emails_per_hour() {
    let h = Harness::new(RegistrationPolicy::Open);
    let auth = registered_with_email(&h, "alice@example.test").await;
    let sent_at_registration = h.emails.sent().len();

    for _ in 0..3 {
        h.auth.resend_email_verification(&auth).await.unwrap();
    }
    assert_eq!(h.emails.sent().len(), sent_at_registration + 3);
    assert!(matches!(
        h.auth.resend_email_verification(&auth).await,
        Err(AppError::RateLimited { .. })
    ));
}

#[tokio::test]
async fn resend_sends_nothing_once_the_address_is_verified() {
    let h = Harness::new(RegistrationPolicy::Open);
    let auth = registered_with_email(&h, "alice@example.test").await;
    let token = h.emails.last_token_for("alice@example.test").unwrap();
    h.auth.verify_email(IP, &token).await.unwrap();

    let before = h.emails.sent().len();
    h.auth.resend_email_verification(&auth).await.unwrap();
    assert_eq!(h.emails.sent().len(), before);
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
async fn enrolment_needs_the_password_and_a_valid_code_and_issues_recovery_codes() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let auth = h.auth.authenticate(&login.token).await.unwrap();
    assert!(h.auth.mfa_status(auth.user.id).await.unwrap().available);

    assert!(matches!(
        h.auth
            .begin_totp_enrollment(&auth, IP, "wrong password!!".into())
            .await,
        Err(AppError::InvalidCredentials)
    ));
    let enrollment = h
        .auth
        .begin_totp_enrollment(&auth, IP, PASSWORD.into())
        .await
        .unwrap();
    assert!(enrollment.provisioning_uri.starts_with("otpauth://totp/"));
    // Pending enrolment does not change login or status.
    assert!(!h.auth.mfa_status(auth.user.id).await.unwrap().enabled);
    assert!(h.auth.login(IP, "alice", PASSWORD.into()).await.is_ok());

    assert!(matches!(
        h.auth.confirm_totp_enrollment(&auth, "000000").await,
        Err(AppError::InvalidMfaCode)
    ));
    let codes = h
        .auth
        .confirm_totp_enrollment(&auth, &FakeTotp::code_at(h.clock.now()))
        .await
        .unwrap();
    assert_eq!(codes.len(), 10);
    let status = h.auth.mfa_status(auth.user.id).await.unwrap();
    assert!(status.enabled);
    assert_eq!(status.recovery_codes_remaining, 10);
    assert!(matches!(
        h.auth
            .begin_totp_enrollment(&auth, IP, PASSWORD.into())
            .await,
        Err(AppError::MfaAlreadyEnabled)
    ));
}

#[tokio::test]
async fn login_with_a_second_factor_needs_a_fresh_valid_code() {
    let h = Harness::new(RegistrationPolicy::Open);
    with_totp(&h).await;

    // The password alone no longer gives a session.
    assert!(matches!(
        h.auth.login(IP, "alice", PASSWORD.into()).await,
        Err(AppError::MfaRequired)
    ));
    let challenge = challenge_for(&h).await;
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &challenge, "000000").await,
        Err(AppError::InvalidMfaCode)
    ));
    let code = FakeTotp::code_at(h.clock.now());
    let login = h
        .auth
        .complete_mfa_login(IP, &challenge, &code)
        .await
        .unwrap();
    assert_eq!(login.user.username.as_str(), "alice");
    assert!(h.auth.authenticate(&login.token).await.is_ok());

    // The same code cannot be used twice, even on a new challenge.
    let again = challenge_for(&h).await;
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &again, &code).await,
        Err(AppError::InvalidMfaCode)
    ));
    // The challenge itself is single-use.
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &challenge, &code).await,
        Err(AppError::InvalidMfaCode)
    ));
    h.clock.advance(Duration::seconds(30));
    let next = FakeTotp::code_at(h.clock.now());
    assert!(h.auth.complete_mfa_login(IP, &again, &next).await.is_ok());
}

#[tokio::test]
async fn challenges_expire_and_run_out_of_attempts() {
    let h = Harness::new(RegistrationPolicy::Open);
    with_totp(&h).await;

    let expiring = challenge_for(&h).await;
    h.clock.advance(Duration::minutes(5));
    let code = FakeTotp::code_at(h.clock.now());
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &expiring, &code).await,
        Err(AppError::InvalidMfaCode)
    ));

    let guessed = challenge_for(&h).await;
    for _ in 0..5 {
        let _ = h.auth.complete_mfa_login(IP, &guessed, "111111").await;
    }
    // Even the right code is refused once the attempts are spent.
    let code = FakeTotp::code_at(h.clock.now());
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &guessed, &code).await,
        Err(AppError::InvalidMfaCode)
    ));
    // A garbage challenge fails the same way.
    assert!(matches!(
        h.auth.complete_mfa_login(IP, "nope", &code).await,
        Err(AppError::InvalidMfaCode)
    ));
}

#[tokio::test]
async fn recovery_codes_work_once_in_any_format() {
    let h = Harness::new(RegistrationPolicy::Open);
    let (auth, codes) = with_totp(&h).await;

    let challenge = challenge_for(&h).await;
    let spaced = codes[0].to_uppercase().replace('-', " ");
    assert!(
        h.auth
            .complete_mfa_login(IP, &challenge, &spaced)
            .await
            .is_ok()
    );
    assert_eq!(
        h.auth
            .mfa_status(auth.user.id)
            .await
            .unwrap()
            .recovery_codes_remaining,
        9
    );
    let again = challenge_for(&h).await;
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &again, &codes[0]).await,
        Err(AppError::InvalidMfaCode)
    ));
    assert!(
        h.auth
            .complete_mfa_login(IP, &again, &codes[1])
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn repeated_wrong_codes_lock_the_account_out_for_the_window() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(1000, 3, 1000));
    with_totp(&h).await;

    for _ in 0..3 {
        let challenge = challenge_for(&h).await;
        assert!(matches!(
            h.auth.complete_mfa_login(IP, &challenge, "111111").await,
            Err(AppError::InvalidMfaCode)
        ));
    }
    let challenge = challenge_for(&h).await;
    let code = FakeTotp::code_at(h.clock.now());
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &challenge, &code).await,
        Err(AppError::RateLimited { .. })
    ));
}

#[tokio::test]
async fn disabling_needs_the_password_and_a_code_and_restores_plain_login() {
    let h = Harness::new(RegistrationPolicy::Open);
    let (auth, _) = with_totp(&h).await;
    let code = FakeTotp::code_at(h.clock.now());

    assert!(matches!(
        h.auth
            .disable_mfa(&auth, IP, "wrong password!!".into(), &code)
            .await,
        Err(AppError::InvalidCredentials)
    ));
    assert!(matches!(
        h.auth
            .disable_mfa(&auth, IP, PASSWORD.into(), "000000")
            .await,
        Err(AppError::InvalidMfaCode)
    ));
    h.auth
        .disable_mfa(&auth, IP, PASSWORD.into(), &code)
        .await
        .unwrap();
    let status = h.auth.mfa_status(auth.user.id).await.unwrap();
    assert!(!status.enabled);
    assert_eq!(status.recovery_codes_remaining, 0);
    assert!(h.auth.login(IP, "alice", PASSWORD.into()).await.is_ok());
}

#[tokio::test]
async fn regenerating_recovery_codes_invalidates_the_old_ones() {
    let h = Harness::new(RegistrationPolicy::Open);
    let (auth, old) = with_totp(&h).await;
    let code = FakeTotp::code_at(h.clock.now());

    let fresh = h
        .auth
        .regenerate_recovery_codes(&auth, IP, PASSWORD.into(), &code)
        .await
        .unwrap();
    assert_eq!(fresh.len(), 10);
    assert!(fresh.iter().all(|code| !old.contains(code)));

    let challenge = challenge_for(&h).await;
    assert!(matches!(
        h.auth.complete_mfa_login(IP, &challenge, &old[0]).await,
        Err(AppError::InvalidMfaCode)
    ));
    assert!(
        h.auth
            .complete_mfa_login(IP, &challenge, &fresh[0])
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_pending_enrolment_can_be_restarted_but_a_confirmed_one_cannot_be_replaced() {
    let h = Harness::new(RegistrationPolicy::Open);
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let login = h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let auth = h.auth.authenticate(&login.token).await.unwrap();
    for _ in 0..2 {
        h.auth
            .begin_totp_enrollment(&auth, IP, PASSWORD.into())
            .await
            .unwrap();
    }
    // Confirming without a pending enrolment (or a second time) fails.
    let code = FakeTotp::code_at(h.clock.now());
    h.auth.confirm_totp_enrollment(&auth, &code).await.unwrap();
    assert!(matches!(
        h.auth.confirm_totp_enrollment(&auth, &code).await,
        Err(AppError::InvalidMfaCode)
    ));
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

#[tokio::test]
async fn repeated_failures_block_the_username_even_with_the_right_password() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(100, 3, 100));
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    for _ in 0..3 {
        let err = h.auth.login(IP, "alice", "wrong password!!".into()).await;
        assert!(matches!(err, Err(AppError::InvalidCredentials)));
    }
    let work_before = h.hasher.password_work();

    // Even the correct password, and even from a different network.
    for ip in [IP, OTHER_IP] {
        let err = h
            .auth
            .login(ip, "alice", PASSWORD.into())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::RateLimited { .. }), "{err:?}");
    }
    assert_eq!(
        h.hasher.password_work(),
        work_before,
        "a limited request must not cost any password hashing"
    );
}

#[tokio::test]
async fn a_successful_login_clears_the_username_failures() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(100, 3, 100));
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    for _ in 0..5 {
        for _ in 0..2 {
            let _ = h.auth.login(IP, "alice", "wrong password!!".into()).await;
        }
        h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    }
}

#[tokio::test]
async fn the_ip_limit_counts_every_attempt_across_usernames() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(3, 100, 100));
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    for name in ["ghost1", "ghost2", "ghost3"] {
        let err = h.auth.login(IP, name, PASSWORD.into()).await;
        assert!(matches!(err, Err(AppError::InvalidCredentials)));
    }
    let blocked = h
        .auth
        .login(IP, "alice", PASSWORD.into())
        .await
        .unwrap_err();
    assert!(matches!(blocked, AppError::RateLimited { .. }));

    // Another network is unaffected.
    h.auth
        .login(OTHER_IP, "alice", PASSWORD.into())
        .await
        .unwrap();
}

#[tokio::test]
async fn successful_logins_also_count_against_the_ip() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(2, 100, 100));
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
    let err = h
        .auth
        .login(IP, "alice", PASSWORD.into())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::RateLimited { .. }));
}

#[tokio::test]
async fn existing_and_unknown_usernames_are_limited_identically() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(100, 2, 100));
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    let mut outcomes = Vec::new();
    for name in ["alice", "ghost"] {
        let mut seen = Vec::new();
        for _ in 0..4 {
            let result = h.auth.login(IP, name, "wrong password!!".into()).await;
            seen.push(match result {
                Err(AppError::InvalidCredentials) => "invalid",
                Err(AppError::RateLimited { .. }) => "limited",
                other => panic!("unexpected: {other:?}"),
            });
        }
        outcomes.push(seen);
    }
    assert_eq!(
        outcomes[0], outcomes[1],
        "limiting must not reveal accounts"
    );
    assert_eq!(outcomes[0], ["invalid", "invalid", "limited", "limited"]);
}

#[tokio::test]
async fn username_limits_ignore_case_and_cannot_be_dodged_with_variants() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(100, 2, 100));
    for name in ["Alice", "ALICE"] {
        let _ = h.auth.login(IP, name, "wrong password!!".into()).await;
    }
    let err = h.auth.login(IP, "aLiCe", "wrong password!!".into()).await;
    assert!(matches!(err, Err(AppError::RateLimited { .. })));
}

#[tokio::test]
async fn rate_limited_responses_report_when_to_retry() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(100, 1, 100));
    let _ = h.auth.login(IP, "ghost", "wrong password!!".into()).await;
    let err = h.auth.login(IP, "ghost", "wrong password!!".into()).await;
    match err {
        Err(AppError::RateLimited { retry_after_secs }) => {
            assert_eq!(retry_after_secs, 15 * 60)
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[tokio::test]
async fn registration_is_limited_per_ip_and_counts_invalid_attempts() {
    let h = Harness::with_limits(RegistrationPolicy::Open, limits(100, 100, 3));
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    assert!(matches!(
        h.auth.register(IP, "x", PASSWORD.into()).await,
        Err(AppError::InvalidUsername(_))
    ));
    assert!(matches!(
        h.auth.register(IP, "alice", PASSWORD.into()).await,
        Err(AppError::UsernameTaken)
    ));
    let work_before = h.hasher.password_work();
    let err = h
        .auth
        .register(IP, "bobby", PASSWORD.into())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::RateLimited { .. }));
    assert_eq!(h.hasher.password_work(), work_before);

    h.auth
        .register(OTHER_IP, "bobby", PASSWORD.into())
        .await
        .unwrap();
}

#[tokio::test]
async fn closed_registration_is_reported_before_rate_limiting() {
    let h = Harness::with_limits(RegistrationPolicy::Closed, limits(100, 100, 0));
    let err = h
        .auth
        .register(IP, "alice", PASSWORD.into())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::RegistrationClosed));
}

#[tokio::test]
async fn generous_limits_do_not_interfere_with_normal_use() {
    let h = Harness::with_limits(RegistrationPolicy::Open, generous_limits());
    h.auth.register(IP, "alice", PASSWORD.into()).await.unwrap();
    h.auth.login(IP, "alice", PASSWORD.into()).await.unwrap();
}
