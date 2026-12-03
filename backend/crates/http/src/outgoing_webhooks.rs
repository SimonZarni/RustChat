use crate::{
    AppState,
    auth::{ApiJson, AuthUser},
    error::ApiError,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_application::{
    error::AppError,
    outgoing_webhooks::{CreateOutgoingWebhook, UpdateOutgoingWebhook},
};
use serde::Deserialize;
use uuid::Uuid;

pub async fn create(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<Uuid>,
    ApiJson(input): ApiJson<CreateOutgoingWebhook>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let service = state.outgoing_webhooks.as_ref().ok_or(AppError::NotFound)?;
    let (webhook, secret) = service
        .create(auth.user.id.as_uuid(), community, input)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({"webhook":webhook,"secret":secret})),
    ))
}
pub async fn list(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let service = state.outgoing_webhooks.as_ref().ok_or(AppError::NotFound)?;
    Ok(Json(
        serde_json::json!({"webhooks":service.list(auth.user.id.as_uuid(),community).await?}),
    ))
}
pub async fn delete(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, webhook)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    state
        .outgoing_webhooks
        .as_ref()
        .ok_or(AppError::NotFound)?
        .delete(auth.user.id.as_uuid(), community, webhook)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn update(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, webhook)): Path<(Uuid, Uuid)>,
    ApiJson(input): ApiJson<UpdateOutgoingWebhook>,
) -> Result<StatusCode, ApiError> {
    state
        .outgoing_webhooks
        .as_ref()
        .ok_or(AppError::NotFound)?
        .update(auth.user.id.as_uuid(), community, webhook, input)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
pub struct Cursor {
    before: Option<Uuid>,
}
pub async fn deliveries(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, webhook)): Path<(Uuid, Uuid)>,
    Query(cursor): Query<Cursor>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let deliveries = state
        .outgoing_webhooks
        .as_ref()
        .ok_or(AppError::NotFound)?
        .deliveries(auth.user.id.as_uuid(), community, webhook, cursor.before)
        .await?;
    let next_cursor = if deliveries.len() == 50 {
        deliveries.last().map(|d| d.id)
    } else {
        None
    };
    Ok(Json(
        serde_json::json!({"deliveries":deliveries,"next_cursor":next_cursor}),
    ))
}
