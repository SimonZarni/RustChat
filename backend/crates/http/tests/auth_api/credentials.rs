//! Password reset and password change.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use rustchat_application::ports::TokenService;
use rustchat_infrastructure::{MIGRATOR, security::OsTokenService};
use serde_json::json;
use sqlx::PgPool;

use crate::harness::{
    Call, CapturedEmail, ORIGIN, PASSWORD, app, app_with_email, get, latest_email_token,
    login_cookie, post_json, register, send,
};
#[sqlx::test(migrator = "MIGRATOR")]
async fn password_reset_is_single_use_and_revokes_existing_sessions(pool: PgPool) {
    let delivery = CapturedEmail::default();
    let pool_for_expiry = pool.clone();
    let app = app_with_email(pool, Arc::new(delivery.clone()));
    let registered = post_json(
        &app,
        "/api/v1/auth/register",
        json!({"username":"recoverable","email":"Recoverable@example.test","password":PASSWORD}),
    )
    .await;
    assert_eq!(registered.status, StatusCode::CREATED);
    let session = login_cookie(&app, "recoverable").await;

    // Recovery only goes to a verified address: until the registration link is followed,
    // a reset request sends nothing.
    let verification_token = latest_email_token(&delivery).await;
    let sent_before = delivery.0.lock().await.len();
    let unverified_request = post_json(
        &app,
        "/api/v1/auth/password-reset/request",
        json!({"email":"recoverable@example.test"}),
    )
    .await;
    assert_eq!(unverified_request.status, StatusCode::ACCEPTED);
    assert_eq!(delivery.0.lock().await.len(), sent_before);
    let verified = post_json(
        &app,
        "/api/v1/auth/email/verify",
        json!({"token": verification_token}),
    )
    .await;
    assert_eq!(verified.status, StatusCode::NO_CONTENT);

    let before_unknown_request = delivery.0.lock().await.len();
    let unknown_email = post_json(
        &app,
        "/api/v1/auth/password-reset/request",
        json!({"email":"unknown@example.test"}),
    )
    .await;
    assert_eq!(unknown_email.status, StatusCode::ACCEPTED);
    assert_eq!(delivery.0.lock().await.len(), before_unknown_request);
    let reset_requested = post_json(
        &app,
        "/api/v1/auth/password-reset/request",
        json!({"email":"recoverable@example.test"}),
    )
    .await;
    assert_eq!(reset_requested.status, StatusCode::ACCEPTED);
    let reset_token = latest_email_token(&delivery).await;

    let reset = post_json(
        &app,
        "/api/v1/auth/password-reset/complete",
        json!({"token":reset_token,"new_password":"a different secure password"}),
    )
    .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);
    let reused = post_json(
        &app,
        "/api/v1/auth/password-reset/complete",
        json!({"token":reset_token,"new_password":"another secure password"}),
    )
    .await;
    assert_eq!(reused.status, StatusCode::BAD_REQUEST);
    let old_session = get(&app, "/api/v1/auth/profile", Some(&session)).await;
    assert_eq!(old_session.status, StatusCode::UNAUTHORIZED);
    let new_login = post_json(
        &app,
        "/api/v1/auth/login",
        json!({"username":"recoverable","password":"a different secure password"}),
    )
    .await;
    assert_eq!(new_login.status, StatusCode::OK);

    let _ = post_json(
        &app,
        "/api/v1/auth/password-reset/request",
        json!({"email":"recoverable@example.test"}),
    )
    .await;
    let expired_token = latest_email_token(&delivery).await;
    let digest = OsTokenService.digest(&expired_token);
    sqlx::query("UPDATE account_tokens SET expires_at = created_at + interval '1 microsecond' WHERE token_digest = $1")
        .bind(digest.0.to_vec())
        .execute(&pool_for_expiry)
        .await
        .unwrap();
    let expired = post_json(
        &app,
        "/api/v1/auth/password-reset/complete",
        json!({"token":expired_token,"new_password":"another secure password"}),
    )
    .await;
    assert_eq!(expired.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn password_change_verifies_current_password_and_revokes_other_sessions(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let current = login_cookie(&app, "alice").await;
    let other = login_cookie(&app, "alice").await;

    let wrong = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/password",
            body: Some(json!({"current_password":"incorrect password", "new_password":"new correct horse battery"})),
            cookie: Some(&current),
            origin: Some(ORIGIN),
        },
    ).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.error_code(), "INVALID_CREDENTIALS");
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&other)).await.status,
        StatusCode::OK
    );

    let invalid_new = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/password",
            body: Some(json!({"current_password":PASSWORD, "new_password":"short"})),
            cookie: Some(&current),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(invalid_new.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&other)).await.status,
        StatusCode::OK
    );

    let changed = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/password",
            body: Some(
                json!({"current_password":PASSWORD, "new_password":"new correct horse battery"}),
            ),
            cookie: Some(&current),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(changed.status, StatusCode::NO_CONTENT);
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&current)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&other)).await.status,
        StatusCode::UNAUTHORIZED
    );

    let old_password = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/login",
            body: Some(json!({"username":"alice", "password":PASSWORD})),
            cookie: None,
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(old_password.status, StatusCode::UNAUTHORIZED);
    let new_password = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/login",
            body: Some(json!({"username":"alice", "password":"new correct horse battery"})),
            cookie: None,
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(new_password.status, StatusCode::OK);
}
