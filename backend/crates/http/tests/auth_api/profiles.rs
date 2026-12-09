//! Profiles, usernames and profile privacy.

use axum::http::{Method, StatusCode};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;

use crate::harness::{Call, ORIGIN, app, get, login_cookie, register, send};
#[sqlx::test(migrator = "MIGRATOR")]
async fn profiles_are_private_authenticated_and_validated(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let alice = login_cookie(&app, "alice").await;

    let unauthorized = get(&app, "/api/v1/auth/profile", None).await;
    assert_eq!(unauthorized.status, StatusCode::UNAUTHORIZED);

    let initial = get(&app, "/api/v1/auth/profile", Some(&alice)).await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(initial.json["profile"]["username"], "alice");
    assert_eq!(initial.json["profile"]["display_name"], "alice");

    let updated = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: "/api/v1/auth/profile",
            body: Some(json!({"display_name":"Alice R.", "bio":"Here to chat."})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK);
    assert_eq!(updated.json["profile"]["display_name"], "Alice R.");
    assert_eq!(updated.json["profile"]["bio"], "Here to chat.");

    let invalid = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: "/api/v1/auth/profile",
            body: Some(json!({"display_name":"x".repeat(65), "bio":""})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(invalid.error_code(), "VALIDATION_ERROR");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn username_can_be_changed_with_validation_and_uniqueness(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice = login_cookie(&app, "alice").await;
    let update = |username: &str| Call {
        method: Method::PATCH,
        uri: "/api/v1/auth/username",
        body: Some(json!({"username": username})),
        cookie: Some(&alice),
        origin: Some(ORIGIN),
    };
    let changed = send(&app, update("alice_new")).await;
    assert_eq!(changed.status, StatusCode::OK);
    assert_eq!(changed.json["user"]["username"], "alice_new");

    let duplicate = send(&app, update("bobby")).await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert_eq!(duplicate.error_code(), "USERNAME_TAKEN");

    let invalid = send(&app, update("x!")).await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn profile_privacy_controls_discovery_and_shared_conversation_visibility(pool: PgPool) {
    let app = app(pool);
    for username in ["alice", "bobby", "carol"] {
        register(&app, username).await;
    }
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let carol = login_cookie(&app, "carol").await;

    let direct = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct","username":"alice"})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(direct.status, StatusCode::CREATED, "{:?}", direct.json);
    let public_profile = get(&app, "/api/v1/users/alice/profile", Some(&carol)).await;
    assert_eq!(public_profile.status, StatusCode::OK);
    assert_eq!(public_profile.json["profile"]["username"], "alice");

    let updated_privacy = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: "/api/v1/auth/privacy",
            body: Some(json!({"discoverable":false,"profile_visibility":"conversation_members"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        updated_privacy.status,
        StatusCode::OK,
        "{:?}",
        updated_privacy.json
    );
    assert_eq!(updated_privacy.json["privacy"]["discoverable"], false);

    let hidden_profile = get(&app, "/api/v1/users/alice/profile", Some(&carol)).await;
    assert_eq!(hidden_profile.status, StatusCode::NOT_FOUND);
    let shared_profile = get(&app, "/api/v1/users/alice/profile", Some(&bobby)).await;
    assert_eq!(shared_profile.status, StatusCode::OK);

    let hidden_direct = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct","username":"alice"})),
            cookie: Some(&carol),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(hidden_direct.status, StatusCode::NOT_FOUND);
    let own_privacy = get(&app, "/api/v1/auth/privacy", Some(&alice)).await;
    assert_eq!(
        own_privacy.json["privacy"]["profile_visibility"],
        "conversation_members"
    );
}
