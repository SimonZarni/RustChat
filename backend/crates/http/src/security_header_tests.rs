use std::sync::Arc;

use axum::{
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
};

use crate::{
    layers::security_headers,
    ops::{append_storage_metrics, measure_storage},
    state::ReadinessProbe,
};

#[tokio::test]
async fn handler_headers_are_preserved() {
    let mut response = StatusCode::OK.into_response();
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    let response = security_headers(response).await;
    assert_eq!(response.headers()[header::REFERRER_POLICY], "same-origin");
}

#[test]
fn storage_metrics_distinguish_disabled_healthy_and_unhealthy() {
    let mut text = String::new();
    append_storage_metrics(&mut text, None);
    assert!(text.contains("rustchat_storage_configured 0\n"));
    assert!(!text.contains("rustchat_storage_ready"));
    for (ready, value) in [(true, 1), (false, 0)] {
        let mut text = String::new();
        append_storage_metrics(&mut text, Some(ready));
        assert!(text.contains("rustchat_storage_configured 1\n"));
        assert!(text.contains(&format!("rustchat_storage_ready {value}\n")));
    }
}

#[tokio::test]
async fn storage_probe_is_bounded_and_disabled_storage_is_absent() {
    assert_eq!(
        measure_storage(&None, std::time::Duration::from_millis(5)).await,
        None
    );
    let hanging: ReadinessProbe = Arc::new(|| Box::pin(std::future::pending()));
    assert_eq!(
        measure_storage(&Some(hanging), std::time::Duration::from_millis(5)).await,
        Some(false)
    );
}
