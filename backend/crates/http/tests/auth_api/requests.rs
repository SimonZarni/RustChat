//! HTTP-level behaviour: health, Origin checks, malformed bodies and unknown routes.

use std::collections::HashSet;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use rustchat_application::auth::RegistrationPolicy;
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

use crate::harness::{
    Call, PASSWORD, app, app_with_readiness_probe, get, login_cookie, post_json, register, send,
    send_raw,
};
#[sqlx::test(migrator = "MIGRATOR")]
async fn healthz_is_ok(pool: PgPool) {
    let application = app(pool.clone());
    let reply = get(&application, "/healthz", None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json, json!({"status": "ok"}));
    let ready = get(&application, "/readyz", None).await;
    assert_eq!(ready.status, StatusCode::OK);
    assert_eq!(ready.json, json!({"status": "ok"}));
    let metrics_response = application
        .clone()
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(metrics_response.status(), StatusCode::OK);
    assert_eq!(
        metrics_response.headers()[header::CONTENT_TYPE],
        "text/plain; version=0.0.4; charset=utf-8"
    );
    let metrics_body = metrics_response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    let metrics_text = String::from_utf8(metrics_body.to_vec()).unwrap();
    assert!(metrics_text.contains("rustchat_http_responses_total{status_class=\"2xx\"} 2"));
    assert!(metrics_text.contains("rustchat_database_ready 1"));
    let unavailable = app_with_readiness_probe(
        pool,
        RegistrationPolicy::Open,
        100,
        None,
        None,
        HashSet::new(),
        || async { false },
    );
    let not_ready = get(&unavailable, "/readyz", None).await;
    let unavailable_metrics = unavailable
        .clone()
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    assert!(
        String::from_utf8(unavailable_metrics.to_vec())
            .unwrap()
            .contains("rustchat_database_ready 0")
    );
    assert_eq!(not_ready.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(not_ready.json, json!({"status": "unavailable"}));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn state_changing_requests_need_an_allowed_origin(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    let cookie = login_cookie(&app, "alice").await;

    for origin in [None, Some("https://evil.example.test"), Some("null")] {
        let reply = send(
            &app,
            Call {
                method: Method::POST,
                uri: "/api/v1/auth/logout",
                body: None,
                cookie: Some(&cookie),
                origin,
            },
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "origin {origin:?}");
        assert_eq!(reply.error_code(), "ORIGIN_NOT_ALLOWED");
    }
    // The blocked attempts did not log the user out.
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&cookie)).await.status,
        StatusCode::OK
    );

    // Login and register are protected too (login CSRF).
    let cross_site_login = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/auth/login",
            body: Some(json!({"username": "alice", "password": PASSWORD})),
            cookie: None,
            origin: Some("https://evil.example.test"),
        },
    )
    .await;
    assert_eq!(cross_site_login.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn malformed_and_oversized_bodies_get_structured_errors(pool: PgPool) {
    let app = app(pool);

    let not_json = send_raw(&app, "/api/v1/auth/login", "{not json", "application/json").await;
    assert_eq!(not_json.status, StatusCode::BAD_REQUEST);
    assert_eq!(not_json.error_code(), "BAD_REQUEST");

    let wrong_type = send_raw(&app, "/api/v1/auth/login", "{}", "text/plain").await;
    assert_eq!(wrong_type.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(wrong_type.error_code(), "BAD_REQUEST");

    let missing_field = post_json(&app, "/api/v1/auth/login", json!({"username": "alice"})).await;
    assert!(missing_field.status.is_client_error());
    assert_eq!(missing_field.error_code(), "BAD_REQUEST");

    let unknown_field = post_json(
        &app,
        "/api/v1/auth/login",
        json!({"username": "alice", "password": PASSWORD, "admin": true}),
    )
    .await;
    assert_eq!(unknown_field.error_code(), "BAD_REQUEST");

    let huge = json!({"username": "alice", "password": "x".repeat(64 * 1024)});
    let too_large = post_json(&app, "/api/v1/auth/login", huge).await;
    assert_eq!(too_large.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(too_large.error_code(), "PAYLOAD_TOO_LARGE");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unknown_api_routes_return_a_structured_404(pool: PgPool) {
    let reply = get(&app(pool), "/api/v1/nope", None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.error_code(), "NOT_FOUND");
}
