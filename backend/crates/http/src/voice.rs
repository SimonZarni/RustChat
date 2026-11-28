//! Short-lived LiveKit room tokens. The API secret never leaves the server.

use axum::{
    Json,
    extract::{Path, State},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac, digest::KeyInit};
use rustchat_domain::{
    conversation::ConversationKind,
    identity::{ChannelId, ConversationId},
};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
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

#[derive(Serialize)]
pub struct CallHistoryEnvelope {
    calls: Vec<rustchat_application::ports::VoiceCallHistory>,
}

pub async fn call_history(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<CallHistoryEnvelope>, ApiError> {
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    Ok(Json(CallHistoryEnvelope {
        calls: notifications
            .voice_call_history(auth.user.id, ConversationId::from_uuid(id))
            .await?,
    }))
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

#[derive(Serialize)]
struct TokenClaims<'a> {
    iss: &'a str,
    sub: String,
    name: String,
    nbf: i64,
    exp: i64,
    video: VideoGrants,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VideoGrants {
    room_join: bool,
    room: String,
    can_publish: bool,
    can_subscribe: bool,
    can_publish_data: bool,
    can_publish_sources: [&'static str; 1],
}

#[derive(Serialize)]
pub(super) struct VoiceToken {
    url: String,
    token: String,
    expires_at: i64,
}

pub async fn token(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw_channel): Path<String>,
) -> Result<Json<VoiceToken>, ApiError> {
    let channel_id = Uuid::parse_str(&raw_channel)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(axum::http::StatusCode::BAD_REQUEST))?;
    if !state
        .communities
        .can_join_voice(auth.user.id, channel_id)
        .await?
    {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let config = state
        .voice
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    Ok(Json(issue_token(
        config,
        auth.user.id.as_uuid(),
        auth.user.username.to_string(),
        format!("rustchat-{}", channel_id.as_uuid()),
    )?))
}

pub async fn conversation_token(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw_conversation): Path<String>,
) -> Result<Json<VoiceToken>, ApiError> {
    let conversation_id = Uuid::parse_str(&raw_conversation)
        .map(ConversationId::from_uuid)
        .map_err(|_| ApiError::BadRequest(axum::http::StatusCode::BAD_REQUEST))?;
    let conversation = state
        .conversations
        .get(auth.user.id, conversation_id)
        .await?;
    if conversation.kind != ConversationKind::Direct && conversation.kind != ConversationKind::Group
    {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    if conversation.kind == ConversationKind::Direct {
        let peer = conversation
            .members
            .iter()
            .find(|member| **member != auth.user.id)
            .ok_or(rustchat_application::error::AppError::NotFound)?;
        if !state
            .conversations
            .share_conversation(auth.user.id, *peer)
            .await?
        {
            return Err(rustchat_application::error::AppError::NotFound.into());
        }
    }
    for community in state.communities.list(auth.user.id).await? {
        if state
            .communities
            .channels(auth.user.id, community.id)
            .await?
            .iter()
            .any(|channel| channel.conversation_id == conversation_id)
        {
            return Err(rustchat_application::error::AppError::NotFound.into());
        }
    }
    let config = state
        .voice
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    Ok(Json(issue_token(
        config,
        auth.user.id.as_uuid(),
        auth.user.username.to_string(),
        format!("rustchat-conv-{}", conversation_id.as_uuid()),
    )?))
}

fn issue_token(
    config: &crate::VoiceConfig,
    user_id: Uuid,
    username: String,
    room: String,
) -> Result<VoiceToken, ApiError> {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let expires_at = now + 600;
    let claims = TokenClaims {
        iss: &config.api_key,
        sub: user_id.to_string(),
        name: username,
        nbf: now - 5,
        exp: expires_at,
        video: VideoGrants {
            room_join: true,
            room,
            can_publish: true,
            can_subscribe: true,
            can_publish_data: false,
            can_publish_sources: ["microphone"],
        },
    };
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&claims).map_err(rustchat_application::error::AppError::internal)?,
    );
    let signing_input = format!("{header}.{payload}");
    let mut mac = Hmac::<Sha256>::new_from_slice(config.api_secret.as_bytes())
        .map_err(rustchat_application::error::AppError::internal)?;
    mac.update(signing_input.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    Ok(VoiceToken {
        url: config.url.clone(),
        token: format!("{signing_input}.{signature}"),
        expires_at,
    })
}
