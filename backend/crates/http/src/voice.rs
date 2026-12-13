//! Voice call invitations and history. Room tokens, moderation and LiveKit
//! webhooks are in the submodules.

mod moderation;
mod tokens;
mod webhook;

pub use moderation::{restore_video, restrict_video, video_restrictions};
pub use tokens::{conversation_token, token};
pub(crate) use webhook::MAX_WEBHOOK_BYTES;
pub use webhook::livekit_webhook;

use axum::{
    Json,
    extract::{Path, Query, State},
};
use rustchat_domain::identity::ConversationId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ApiError, AppState, auth::AuthUser};

#[derive(Serialize)]
pub struct CallStarted {
    id: Uuid,
}

#[derive(Serialize)]
pub struct CallsEnvelope {
    calls: Vec<rustchat_application::ports::VoiceCallInvitation>,
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    limit: Option<usize>,
    before: Option<String>,
}

const DEFAULT_HISTORY_LIMIT: usize = 50;
const MAX_HISTORY_LIMIT: usize = 100;

/// Cursors are `<created_at unix microseconds>_<call id>`: a composite key, so
/// paging is stable when several calls share a timestamp.
fn parse_history_cursor(raw: &str) -> Option<(time::OffsetDateTime, Uuid)> {
    let (micros, id) = raw.split_once('_')?;
    let micros: i128 = micros.parse().ok()?;
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?).ok()?;
    Some((at, Uuid::parse_str(id).ok()?))
}

pub async fn call_history(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(id): Path<Uuid>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<rustchat_application::ports::VoiceCallHistoryPage>, ApiError> {
    let limit = query.limit.unwrap_or(DEFAULT_HISTORY_LIMIT);
    if limit == 0 || limit > MAX_HISTORY_LIMIT {
        return Err(ApiError::BadRequest(axum::http::StatusCode::BAD_REQUEST));
    }
    let before = match query.before.as_deref() {
        None => None,
        Some(raw) => Some(
            parse_history_cursor(raw)
                .ok_or(ApiError::BadRequest(axum::http::StatusCode::BAD_REQUEST))?,
        ),
    };
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    Ok(Json(
        notifications
            .voice_call_history(auth.user.id, ConversationId::from_uuid(id), before, limit)
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallResponse {
    response: String,
}

#[derive(Serialize)]
pub struct CallResponseResult {
    conversation_id: Uuid,
}

fn signal_call(state: &AppState, recipient: rustchat_domain::identity::UserId, call: Uuid) {
    state.publish_notification(crate::NotificationEvent {
        event_id: call,
        recipient_id: recipient.as_uuid(),
        kind: "voice_call".to_owned(),
        occurred_at: time::OffsetDateTime::now_utc(),
    });
}

pub async fn start_call(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(id): Path<Uuid>,
) -> Result<(axum::http::StatusCode, Json<CallStarted>), ApiError> {
    if state.voice.is_none() {
        return Err(rustchat_application::error::AppError::VoiceUnavailable.into());
    }
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    let (call, recipients) = notifications
        .create_voice_call(auth.user.id, ConversationId::from_uuid(id))
        .await?;
    for recipient in recipients {
        signal_call(&state, recipient, call);
        let notifications = notifications.clone();
        tokio::spawn(async move {
            if let Err(error) = notifications
                .dispatch_voice_call_push(recipient, call)
                .await
            {
                tracing::warn!(%error, "could not dispatch voice call push");
            }
        });
    }
    Ok((
        axum::http::StatusCode::CREATED,
        Json(CallStarted { id: call }),
    ))
}

pub async fn list_calls(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<CallsEnvelope>, ApiError> {
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    Ok(Json(CallsEnvelope {
        calls: notifications.voice_calls(auth.user.id).await?,
    }))
}

pub async fn call_progress(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<rustchat_application::ports::VoiceCallProgress>, ApiError> {
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    Ok(Json(
        notifications.voice_call_progress(auth.user.id, id).await?,
    ))
}

pub async fn respond_call(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(id): Path<Uuid>,
    crate::auth::ApiJson(body): crate::auth::ApiJson<CallResponse>,
) -> Result<Json<CallResponseResult>, ApiError> {
    if body.response == "accepted" && state.voice.is_none() {
        return Err(rustchat_application::error::AppError::VoiceUnavailable.into());
    }
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    let (conversation, caller) = notifications
        .respond_voice_call(auth.user.id, id, &body.response)
        .await?;
    signal_call(&state, caller, id);
    signal_call(&state, auth.user.id, id);
    Ok(Json(CallResponseResult {
        conversation_id: conversation.as_uuid(),
    }))
}

pub async fn end_call(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(id): Path<Uuid>,
) -> Result<axum::http::StatusCode, ApiError> {
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    let recipients = notifications.end_voice_call(auth.user.id, id).await?;
    for recipient in recipients {
        signal_call(&state, recipient, id);
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}
