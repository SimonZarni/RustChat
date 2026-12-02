mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrator = "MIGRATOR")]
async fn join_protection_is_shared_permission_checked_and_preserves_retries(pool: PgPool) {
    let a = app(pool.clone(), Options::default());
    let b = app(pool.clone(), Options::default());
    for username in ["joinowner", "joinone", "jointwo", "jointhree"] {
        register(&a, username).await;
    }
    let owner = sign_in_existing(&a, "joinowner").await;
    let one = sign_in_existing(&a, "joinone").await;
    let two = sign_in_existing(&a, "jointwo").await;
    let three = sign_in_existing(&a, "jointhree").await;
    let created = call(
        &a,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Join protection"})),
        Some(&owner),
    )
    .await;
    let id = created.json["community"]["id"].as_str().unwrap();
    let settings = format!("/api/v1/communities/{id}/join-controls");
    let valid = json!({"join_limit":2,"pause_seconds":60});
    assert_eq!(
        call(&a, Method::PUT, &settings, Some(valid.clone()), Some(&one))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &a,
            Method::PUT,
            &settings,
            Some(json!({"join_limit":2,"pause_seconds":1})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(
            &a,
            Method::PUT,
            &settings,
            Some(valid.clone()),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let invite = call(
        &a,
        Method::POST,
        &format!("/api/v1/communities/{id}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    let join = json!({"invite_code": invite.json["invite_code"]});
    let path = "/api/v1/communities/join";
    assert_eq!(
        call(&a, Method::POST, path, Some(join.clone()), Some(&one))
            .await
            .status,
        StatusCode::OK
    );
    let (second, third) = tokio::join!(
        call(&a, Method::POST, path, Some(join.clone()), Some(&two)),
        call(&b, Method::POST, path, Some(join.clone()), Some(&three))
    );
    assert!([second.status, third.status].contains(&StatusCode::OK));
    assert!([second.status, third.status].contains(&StatusCode::TOO_MANY_REQUESTS));
    let limited = if second.status == StatusCode::TOO_MANY_REQUESTS {
        &second
    } else {
        &third
    };
    assert_eq!(limited.json["error"]["code"], "JOINS_PAUSED");
    assert_eq!(
        call(
            &a,
            Method::POST,
            path,
            Some(json!({"invite_code":"invalid-invite-code-that-is-long-enough"})),
            Some(&one)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&a, Method::POST, path, Some(join.clone()), Some(&one))
            .await
            .status,
        StatusCode::OK
    );
    let current = call(&a, Method::GET, &settings, None, Some(&owner)).await;
    assert!(current.json["paused_until"].is_string());
    let audit = call(
        &a,
        Method::GET,
        &format!("/api/v1/communities/{id}/audit"),
        None,
        Some(&owner),
    )
    .await;
    assert!(
        audit.json["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event_type"] == "join.paused")
    );
    assert_eq!(
        call(&a, Method::PUT, &settings, Some(valid), Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let blocked = if second.status == StatusCode::TOO_MANY_REQUESTS {
        &two
    } else {
        &three
    };
    assert_eq!(
        call(&a, Method::POST, path, Some(join), Some(blocked))
            .await
            .status,
        StatusCode::OK
    );
}
