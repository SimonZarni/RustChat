//! Registration, login, logout, account lifecycle and secret storage.

use axum::http::{Method, StatusCode, header};
use rustchat_application::auth::RegistrationPolicy;
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::harness::{
    COOKIE_NAME, Call, ORIGIN, PASSWORD, app, app_with, authed, get, login_cookie, post_json,
    register, send,
};
#[sqlx::test(migrator = "MIGRATOR")]
async fn register_creates_a_user_without_leaking_secrets(pool: PgPool) {
    let app = app(pool);
    let reply = register(&app, "Alice").await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.json["user"]["username"], "alice");
    assert!(reply.json["user"]["id"].is_string());
    let text = reply.json.to_string();
    assert!(!text.contains("password"), "response leaked: {text}");
    assert!(reply.session_cookie().is_none(), "register must not log in");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn register_rejects_a_taken_username_case_insensitively(pool: PgPool) {
    let app = app(pool);
    assert_eq!(register(&app, "alice").await.status, StatusCode::CREATED);
    let again = register(&app, "ALICE").await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.error_code(), "USERNAME_TAKEN");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn register_validates_input(pool: PgPool) {
    let app = app(pool);
    let bad_name = register(&app, "no spaces allowed").await;
    assert_eq!(bad_name.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_name.error_code(), "VALIDATION_ERROR");

    let weak = post_json(
        &app,
        "/api/v1/auth/register",
        json!({"username": "alice", "password": "short"}),
    )
    .await;
    assert_eq!(weak.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(weak.error_code(), "VALIDATION_ERROR");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn register_is_refused_when_closed(pool: PgPool) {
    let app = app_with(pool, RegistrationPolicy::Closed);
    let reply = register(&app, "alice").await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.error_code(), "REGISTRATION_CLOSED");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn login_sets_a_hardened_session_cookie(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let reply = post_json(
        &app,
        "/api/v1/auth/login",
        json!({"username": "Alice", "password": PASSWORD}),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json["user"]["username"], "alice");

    let cookie = reply.set_cookie_header();
    assert!(cookie.starts_with("__Host-rustchat_session="), "{cookie}");
    for attribute in [
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/",
        "Max-Age=",
    ] {
        assert!(cookie.contains(attribute), "missing {attribute}: {cookie}");
    }
    assert!(
        !cookie.contains("Domain"),
        "__Host- cookies must not set Domain"
    );
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn failed_logins_are_indistinguishable(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let wrong_password = post_json(
        &app,
        "/api/v1/auth/login",
        json!({"username": "alice", "password": "wrong password!!"}),
    )
    .await;
    let unknown_user = post_json(
        &app,
        "/api/v1/auth/login",
        json!({"username": "nobody", "password": "wrong password!!"}),
    )
    .await;
    let malformed_name = post_json(
        &app,
        "/api/v1/auth/login",
        json!({"username": "no spaces!", "password": "wrong password!!"}),
    )
    .await;
    for reply in [&wrong_password, &unknown_user, &malformed_name] {
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert_eq!(reply.error_code(), "INVALID_CREDENTIALS");
        assert!(reply.session_cookie().is_none());
    }
    assert_eq!(wrong_password.json, unknown_user.json);
    assert_eq!(wrong_password.json, malformed_name.json);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn me_requires_a_valid_session(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let cookie = login_cookie(&app, "alice").await;

    let ok = get(&app, "/api/v1/auth/me", Some(&cookie)).await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.json["user"]["username"], "alice");

    let none = get(&app, "/api/v1/auth/me", None).await;
    assert_eq!(none.status, StatusCode::UNAUTHORIZED);
    assert_eq!(none.error_code(), "UNAUTHENTICATED");

    let forged = format!("{COOKIE_NAME}=not-a-real-token");
    let bad = get(&app, "/api/v1/auth/me", Some(&forged)).await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);

    // The same token under the wrong cookie name is not accepted.
    let token = cookie.split_once('=').unwrap().1;
    let renamed = format!("rustchat_session={token}");
    let wrong_name = get(&app, "/api/v1/auth/me", Some(&renamed)).await;
    assert_eq!(wrong_name.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn logout_revokes_the_session_and_clears_the_cookie(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let cookie = login_cookie(&app, "alice").await;

    let reply = authed(&app, Method::POST, "/api/v1/auth/logout", &cookie).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(reply.set_cookie_header().contains("Max-Age=0"));

    let after = get(&app, "/api/v1/auth/me", Some(&cookie)).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED, "token must be dead");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn account_lifecycle_revokes_sessions_reactivates_and_retains_deletion_tombstone(
    pool: PgPool,
) {
    let app = app(pool.clone());
    let alice_registration = register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice_id =
        Uuid::parse_str(alice_registration.json["user"]["id"].as_str().unwrap()).unwrap();
    let alice_cookie = login_cookie(&app, "alice").await;
    let bobby_cookie = login_cookie(&app, "bobby").await;
    let owned_community = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities",
            body: Some(json!({"name":"Owned space", "description":""})),
            cookie: Some(&alice_cookie),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(owned_community.status, StatusCode::CREATED);
    let blocked_deactivation = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/deactivate",
            body: Some(json!({"current_password":PASSWORD})),
            cookie: Some(&alice_cookie),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(blocked_deactivation.status, StatusCode::CONFLICT);
    assert_eq!(
        blocked_deactivation.error_code(),
        "ACCOUNT_OWNS_COMMUNITIES"
    );
    let community_uri = format!(
        "/api/v1/communities/{}",
        owned_community.json["community"]["id"].as_str().unwrap()
    );
    let removed_community = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &community_uri,
            body: Some(json!({"confirm":true})),
            cookie: Some(&alice_cookie),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(removed_community.status, StatusCode::NO_CONTENT);
    let direct = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"bobby"})),
            cookie: Some(&alice_cookie),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(direct.status, StatusCode::CREATED);
    let conversation_id = direct.json["conversation"]["id"].as_str().unwrap();
    let message_uri = format!("/api/v1/conversations/{conversation_id}/messages");
    let message = send(&app, Call {
        method: Method::POST,
        uri: &message_uri,
        body: Some(json!({"client_message_id":"00000000-0000-7000-8000-000000000001", "content":"History survives account deletion"})),
        cookie: Some(&alice_cookie),
        origin: Some(ORIGIN),
    }).await;
    assert_eq!(message.status, StatusCode::CREATED);
    let first = login_cookie(&app, "alice").await;
    let other = login_cookie(&app, "alice").await;
    let deactivated = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/deactivate",
            body: Some(json!({"current_password": PASSWORD})),
            cookie: Some(&first),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(deactivated.status, StatusCode::NO_CONTENT);
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&first)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&other)).await.status,
        StatusCode::UNAUTHORIZED
    );

    let reactivated = send(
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
    assert_eq!(reactivated.status, StatusCode::OK);
    let current = reactivated.session_cookie().unwrap();
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&current)).await.status,
        StatusCode::OK
    );

    let unconfirmed = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/delete",
            body: Some(json!({"current_password":PASSWORD, "confirm":false})),
            cookie: Some(&current),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(unconfirmed.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&current)).await.status,
        StatusCode::OK
    );

    let deleted = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/delete",
            body: Some(json!({"current_password":PASSWORD, "confirm":true})),
            cookie: Some(&current),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&current)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let retained_message: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM messages WHERE sender_id=$1 AND conversation_id=$2 AND content='History survives account deletion')")
        .bind(alice_id).bind(Uuid::parse_str(conversation_id).unwrap()).fetch_one(&pool).await.unwrap();
    assert!(retained_message);
    let former_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members WHERE user_id=$1 AND conversation_id=$2)")
        .bind(alice_id).bind(Uuid::parse_str(conversation_id).unwrap()).fetch_one(&pool).await.unwrap();
    assert!(!former_member);
    let history = get(&app, &message_uri, Some(&bobby_cookie)).await;
    assert_eq!(history.status, StatusCode::OK);
    assert_eq!(
        history.json["messages"][0]["content"],
        "History survives account deletion"
    );
    let tombstone: (
        Option<time::OffsetDateTime>,
        Option<time::OffsetDateTime>,
        String,
    ) = sqlx::query_as(
        "SELECT deactivated_at, deleted_at, username FROM users WHERE deleted_at IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(tombstone.0.is_some() && tombstone.1.is_some());
    assert!(tombstone.2.starts_with("deleted_"));
    let old_login = send(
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
    assert_eq!(old_login.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn secrets_are_not_stored_in_the_clear(pool: PgPool) {
    let app = app(pool.clone());
    register(&app, "alice").await;
    let cookie = login_cookie(&app, "alice").await;
    let token = cookie.split_once('=').unwrap().1.to_owned();

    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$"), "{hash}");
    assert!(!hash.contains(PASSWORD));

    let digest: Vec<u8> = sqlx::query_scalar("SELECT token_digest FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(digest.len(), 32);
    assert_ne!(digest, token.as_bytes(), "raw token must not be persisted");
}
