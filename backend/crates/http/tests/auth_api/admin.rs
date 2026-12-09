//! Instance administration.

use std::collections::HashSet;

use axum::http::{Method, StatusCode};
use rustchat_application::auth::RegistrationPolicy;
use rustchat_domain::identity::UserId;
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::harness::{
    Call, ORIGIN, PASSWORD, app, app_with_readiness_probe, get, login_cookie, register, send,
};
#[sqlx::test(migrator = "MIGRATOR")]
async fn instance_admins_can_list_and_suspend_users_with_audited_session_revocation(pool: PgPool) {
    let bootstrap = app(pool.clone());
    let alice_registration = register(&bootstrap, "alice").await;
    let bobby_registration = register(&bootstrap, "bobby").await;
    let alice_id =
        Uuid::parse_str(alice_registration.json["user"]["id"].as_str().unwrap()).unwrap();
    let bobby_id =
        Uuid::parse_str(bobby_registration.json["user"]["id"].as_str().unwrap()).unwrap();
    let alice = login_cookie(&bootstrap, "alice").await;
    let bobby = login_cookie(&bootstrap, "bobby").await;

    let admin_app = app_with_readiness_probe(
        pool.clone(),
        RegistrationPolicy::Open,
        100,
        None,
        None,
        HashSet::from([UserId::from_uuid(alice_id)]),
        || async { true },
    );
    let users = get(&admin_app, "/api/v1/admin/users", Some(&alice)).await;
    assert_eq!(users.status, StatusCode::OK);
    assert_eq!(users.json["users"].as_array().unwrap().len(), 2);
    assert!(users.json["users"][0].get("password_hash").is_none());
    assert_eq!(
        get(&admin_app, "/api/v1/admin/users", Some(&bobby))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    let suspension_uri = format!("/api/v1/admin/users/{bobby_id}/suspension");
    let self_suspension = send(
        &admin_app,
        Call {
            method: Method::PUT,
            uri: &format!("/api/v1/admin/users/{alice_id}/suspension"),
            body: Some(json!({"suspended":true})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(self_suspension.status, StatusCode::CONFLICT);
    assert_eq!(self_suspension.error_code(), "CANNOT_SUSPEND_SELF");

    let suspended = send(
        &admin_app,
        Call {
            method: Method::PUT,
            uri: &suspension_uri,
            body: Some(json!({"suspended":true})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(suspended.status, StatusCode::OK);
    assert!(!suspended.json["user"]["suspended_at"].is_null());
    assert_eq!(
        get(&admin_app, "/api/v1/auth/me", Some(&bobby))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            &admin_app,
            Call {
                method: Method::POST,
                uri: "/api/v1/auth/login",
                body: Some(json!({"username":"bobby", "password":PASSWORD})),
                cookie: None,
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );

    let unsuspended = send(
        &admin_app,
        Call {
            method: Method::PUT,
            uri: &suspension_uri,
            body: Some(json!({"suspended":false})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(unsuspended.status, StatusCode::OK);
    assert!(unsuspended.json["user"]["suspended_at"].is_null());
    assert_eq!(
        send(
            &admin_app,
            Call {
                method: Method::POST,
                uri: "/api/v1/auth/login",
                body: Some(json!({"username":"bobby", "password":PASSWORD})),
                cookie: None,
                origin: Some(ORIGIN),
            }
        )
        .await
        .status,
        StatusCode::OK
    );

    let audit_count: i64 = sqlx::query_scalar("SELECT count(*) FROM instance_admin_audit_log WHERE actor_user_id = $1 AND target_user_id = $2")
        .bind(alice_id)
        .bind(bobby_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audit_count, 2);
}
