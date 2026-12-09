//! Listing, revoking and expiring sessions.

use axum::http::{Method, StatusCode};
use rustchat_infrastructure::MIGRATOR;
use sqlx::PgPool;

use crate::harness::{app, authed, get, login_cookie, register};
#[sqlx::test(migrator = "MIGRATOR")]
async fn sessions_can_be_listed_and_revoked(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let first = login_cookie(&app, "alice").await;
    let second = login_cookie(&app, "alice").await;

    let listed = get(&app, "/api/v1/auth/sessions", Some(&first)).await;
    assert_eq!(listed.status, StatusCode::OK);
    let sessions = listed.json["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions.iter().filter(|s| s["current"] == true).count(), 1);
    let other = sessions.iter().find(|s| s["current"] == false).unwrap();
    let other_id = other["id"].as_str().unwrap().to_owned();

    let uri = format!("/api/v1/auth/sessions/{other_id}");
    let revoked = authed(&app, Method::DELETE, &uri, &first).await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT);

    // Exactly one of the two tokens died, and it is not the caller's.
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&first)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&second)).await.status,
        StatusCode::UNAUTHORIZED
    );

    let again = authed(&app, Method::DELETE, &uri, &first).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_user_cannot_see_or_revoke_another_users_sessions(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;

    let alice_sessions = get(&app, "/api/v1/auth/sessions", Some(&alice)).await;
    let alice_session_id = alice_sessions.json["sessions"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let bobby_view = get(&app, "/api/v1/auth/sessions", Some(&bobby)).await;
    let bobby_sessions = bobby_view.json["sessions"].as_array().unwrap();
    assert_eq!(bobby_sessions.len(), 1);
    assert_ne!(bobby_sessions[0]["id"], alice_session_id.as_str());

    let uri = format!("/api/v1/auth/sessions/{alice_session_id}");
    let attempt = authed(&app, Method::DELETE, &uri, &bobby).await;
    assert_eq!(attempt.status, StatusCode::NOT_FOUND);
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&alice)).await.status,
        StatusCode::OK,
        "alice's session must survive"
    );

    let garbage = authed(
        &app,
        Method::DELETE,
        "/api/v1/auth/sessions/not-a-uuid",
        &bobby,
    )
    .await;
    assert_eq!(garbage.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_expired_session_is_rejected(pool: PgPool) {
    let app = app(pool.clone());
    register(&app, "alice").await;
    let cookie = login_cookie(&app, "alice").await;
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&cookie)).await.status,
        StatusCode::OK
    );

    // Move expiry into the past while keeping `expires_at > created_at`.
    sqlx::query(
        "UPDATE sessions SET created_at = now() - interval '2 days', \
         expires_at = now() - interval '1 day'",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
}
