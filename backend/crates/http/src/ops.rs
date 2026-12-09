//! Operational endpoints: health, readiness and Prometheus metrics.

use std::sync::atomic::Ordering;

use axum::{
    Json,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::Serialize;

use crate::state::{AppState, ReadinessProbe};
#[derive(Serialize)]
pub(crate) struct Health {
    status: &'static str,
}

pub(crate) async fn healthz() -> Json<Health> {
    Json(Health { status: "ok" })
}

pub(crate) async fn readyz(State(state): State<AppState>) -> (StatusCode, Json<Health>) {
    let ready = (state.readiness_probe)().await;
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(Health {
            status: if ready { "ok" } else { "unavailable" },
        }),
    )
}

pub(crate) async fn collect_http_metrics(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let response = next.run(request).await;
    let status_class = (response.status().as_u16() as usize / 100).clamp(1, 5);
    state.metrics.responses_by_class[status_class - 1].fetch_add(1, Ordering::Relaxed);
    response
}

pub(crate) async fn metrics(State(state): State<AppState>) -> impl IntoResponse {
    let mut body = String::from(
        "# HELP rustchat_http_responses_total HTTP responses grouped by status class.\n# TYPE rustchat_http_responses_total counter\n",
    );
    for (index, class) in ["1xx", "2xx", "3xx", "4xx", "5xx"].into_iter().enumerate() {
        let value = state.metrics.responses_by_class[index].load(Ordering::Relaxed);
        body.push_str(&format!(
            "rustchat_http_responses_total{{status_class=\"{class}\"}} {value}\n"
        ));
    }
    let database_ready = u8::from((state.readiness_probe)().await);
    body.push_str(&format!("# HELP rustchat_database_ready Whether the database readiness probe succeeds.\n# TYPE rustchat_database_ready gauge\nrustchat_database_ready {database_ready}\n"));
    let storage_ready =
        measure_storage(&state.storage_probe, std::time::Duration::from_secs(3)).await;
    append_storage_metrics(&mut body, storage_ready);
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
}

pub(crate) async fn measure_storage(
    probe: &Option<ReadinessProbe>,
    deadline: std::time::Duration,
) -> Option<bool> {
    match probe {
        Some(probe) => Some(
            tokio::time::timeout(deadline, probe())
                .await
                .unwrap_or(false),
        ),
        None => None,
    }
}

pub(crate) fn append_storage_metrics(body: &mut String, ready: Option<bool>) {
    body.push_str("# HELP rustchat_storage_configured Whether attachment storage is configured.\n# TYPE rustchat_storage_configured gauge\n");
    body.push_str(&format!(
        "rustchat_storage_configured {}\n",
        u8::from(ready.is_some())
    ));
    if let Some(ready) = ready {
        body.push_str("# HELP rustchat_storage_ready Whether the authenticated bucket probe succeeds.\n# TYPE rustchat_storage_ready gauge\n");
        body.push_str(&format!("rustchat_storage_ready {}\n", u8::from(ready)));
    }
}
