//! Synchronized drafts.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use rustchat_domain::identity::MessageId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::parse_id;
#[derive(Deserialize)]
pub struct DraftQuery {
    user_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDraft {
    user_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
    content: String,
    reply_to_message_id: Option<Uuid>,
    revision: i64,
    operation_id: Uuid,
}

#[derive(Serialize)]
pub struct DraftDto {
    content: String,
    revision: i64,
    reply_to_message_id: Option<Uuid>,
    reply_to_preview: Option<String>,
    operation_id: Option<Uuid>,
}

pub async fn get_draft(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(query): Query<DraftQuery>,
) -> Result<Json<DraftDto>, ApiError> {
    if query.user_id.is_some_and(|id| id != auth.user.id.as_uuid()) {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let draft = state
        .messages
        .get_draft(
            auth.user.id,
            parse_id(&raw)?,
            query.thread_root_id.map(MessageId::from_uuid),
        )
        .await?;
    Ok(Json(draft.map_or(
        DraftDto {
            content: String::new(),
            revision: 0,
            reply_to_message_id: None,
            reply_to_preview: None,
            operation_id: None,
        },
        |d| DraftDto {
            content: d.content,
            revision: d.revision,
            reply_to_message_id: d.reply_to_message_id.map(|id| id.as_uuid()),
            reply_to_preview: d.reply_to_preview,
            operation_id: Some(d.operation_id),
        },
    )))
}

pub async fn save_draft(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<SaveDraft>,
) -> Result<Json<DraftDto>, ApiError> {
    if body.user_id.is_some_and(|id| id != auth.user.id.as_uuid()) {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let draft = state
        .messages
        .save_draft(
            auth.user.id,
            parse_id(&raw)?,
            body.thread_root_id.map(MessageId::from_uuid),
            body.content,
            body.reply_to_message_id.map(MessageId::from_uuid),
            body.revision,
            body.operation_id,
        )
        .await?;
    Ok(Json(DraftDto {
        content: draft.content,
        revision: draft.revision,
        reply_to_message_id: draft.reply_to_message_id.map(|id| id.as_uuid()),
        reply_to_preview: draft.reply_to_preview,
        operation_id: Some(draft.operation_id),
    }))
}
