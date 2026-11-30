mod common;

use axum::http::{Method, StatusCode, header};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use sqlx::PgPool;

#[sqlx::test(migrator = "MIGRATOR")]
async fn headers_cover_api_errors_health_and_webhooks(pool: PgPool) {
    let api = app(pool, Options::default());
    let session = sign_in(&api, "headercheck").await;
    let ok = call(&api, Method::GET, "/api/v1/auth/me", None, Some(&session)).await;
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(ok.headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(
        ok.headers[header::CONTENT_SECURITY_POLICY],
        "default-src 'none'; frame-ancestors 'none'"
    );
    assert_eq!(ok.headers[header::CACHE_CONTROL], "no-store");
    for (method, path, expected) in [
        (Method::GET, "/api/v1/auth/me", StatusCode::UNAUTHORIZED),
        (Method::GET, "/api/v1/not-a-route", StatusCode::NOT_FOUND),
        (Method::GET, "/healthz", StatusCode::OK),
        (Method::GET, "/not-a-route", StatusCode::NOT_FOUND),
        (Method::GET, "/metrics", StatusCode::OK),
        (
            Method::POST,
            "/webhooks/livekit",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            Method::POST,
            "/api/v1/webhooks/00000000-0000-0000-0000-000000000000/invalid",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let body = (method == Method::POST).then(|| serde_json::json!({"content":"test"}));
        let response = call(&api, method, path, body, None).await;
        assert_eq!(response.status, expected, "{path}");
        assert_eq!(response.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(response.headers[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(
            response.headers[header::CONTENT_SECURITY_POLICY],
            "default-src 'none'; frame-ancestors 'none'"
        );
        if path.starts_with("/api/v1/") && !path.starts_with("/api/v1/webhooks/") {
            assert_eq!(response.headers[header::CACHE_CONTROL], "no-store");
        }
    }
}
