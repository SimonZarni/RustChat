//! Read and delivery cursors.

use axum::{
    Json,
    extract::{Path, State},
};
use serde::Serialize;
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{UpdateReadCursor, parse_id};
#[derive(Serialize)]
pub struct ReadCursorDto {
    user_id: Uuid,
    sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: time::OffsetDateTime,
}

impl From<rustchat_domain::message::ReadCursor> for ReadCursorDto {
    fn from(cursor: rustchat_domain::message::ReadCursor) -> Self {
        Self {
            user_id: cursor.user_id.as_uuid(),
            sequence: cursor.sequence,
            updated_at: cursor.updated_at,
        }
    }
}

#[derive(Serialize)]
pub struct ReadCursorEnvelope {
    cursor: ReadCursorDto,
}

#[derive(Serialize)]
pub struct ReadCursorsEnvelope {
    cursors: Vec<ReadCursorDto>,
}

#[derive(Serialize)]
pub struct DeliveryCursorDto {
    user_id: Uuid,
    sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: time::OffsetDateTime,
}

impl From<rustchat_domain::message::DeliveryCursor> for DeliveryCursorDto {
    fn from(cursor: rustchat_domain::message::DeliveryCursor) -> Self {
        Self {
            user_id: cursor.user_id.as_uuid(),
            sequence: cursor.sequence,
            updated_at: cursor.updated_at,
        }
    }
}

#[derive(Serialize)]
pub struct DeliveryCursorEnvelope {
    cursor: DeliveryCursorDto,
}

#[derive(Serialize)]
pub struct DeliveryCursorsEnvelope {
    cursors: Vec<DeliveryCursorDto>,
}

pub async fn advance_read_cursor(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<ReadCursorEnvelope>, ApiError> {
    let conversation = parse_id(&raw)?;
    let cursor = state
        .messages
        .advance_read_cursor(auth.user.id, conversation, body.sequence)
        .await?;
    state.publish_read_cursor(crate::ReadCursorEvent {
        conversation_id: conversation.as_uuid(),
        user_id: cursor.user_id.as_uuid(),
        sequence: cursor.sequence,
        occurred_at: cursor.updated_at,
    });
    Ok(Json(ReadCursorEnvelope {
        cursor: cursor.into(),
    }))
}

/// `POST /conversations/{id}/read-cursor/rewind`: mark messages after `sequence` unread again.
pub async fn rewind_read_cursor(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<ReadCursorEnvelope>, ApiError> {
    let conversation = parse_id(&raw)?;
    let cursor = state
        .messages
        .rewind_read_cursor(auth.user.id, conversation, body.sequence)
        .await?;
    state.publish_read_cursor(crate::ReadCursorEvent {
        conversation_id: conversation.as_uuid(),
        user_id: cursor.user_id.as_uuid(),
        sequence: cursor.sequence,
        occurred_at: cursor.updated_at,
    });
    Ok(Json(ReadCursorEnvelope {
        cursor: cursor.into(),
    }))
}

pub async fn read_cursors(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<ReadCursorsEnvelope>, ApiError> {
    let cursors = state
        .messages
        .read_cursors(auth.user.id, parse_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(ReadCursorsEnvelope { cursors }))
}

pub async fn advance_delivery_cursor(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<DeliveryCursorEnvelope>, ApiError> {
    let conversation = parse_id(&raw)?;
    let cursor = state
        .messages
        .advance_delivery_cursor(auth.user.id, conversation, body.sequence)
        .await?;
    if cursor.advanced {
        state.publish_delivery_cursor(crate::DeliveryCursorEvent {
            conversation_id: conversation.as_uuid(),
            user_id: cursor.user_id.as_uuid(),
            sequence: cursor.sequence,
            occurred_at: cursor.updated_at,
        });
    }
    Ok(Json(DeliveryCursorEnvelope {
        cursor: cursor.into(),
    }))
}

pub async fn delivery_cursors(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<DeliveryCursorsEnvelope>, ApiError> {
    let cursors = state
        .messages
        .delivery_cursors(auth.user.id, parse_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(DeliveryCursorsEnvelope { cursors }))
}
