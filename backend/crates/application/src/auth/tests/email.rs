//! Email verification.

use super::*;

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
