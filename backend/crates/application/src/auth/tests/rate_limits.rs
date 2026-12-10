//! Authentication rate limiting.

use super::*;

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
