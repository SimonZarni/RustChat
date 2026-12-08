//! Short-lived LiveKit room tokens. The API secret never leaves the server.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::HeaderMap,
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

/// Largest webhook body accepted; LiveKit events are a few hundred bytes.
pub(crate) const MAX_WEBHOOK_BYTES: usize = 64 * 1024;
const WEBHOOK_CLOCK_SKEW_SECS: i64 = 60;

#[derive(Deserialize)]
struct WebhookClaims {
    iss: String,
    exp: Option<i64>,
    nbf: Option<i64>,
    sha256: Option<String>,
}

#[derive(Deserialize)]
struct WebhookRoom {
    name: String,
}

#[derive(Deserialize)]
struct WebhookParticipant {
    identity: String,
}

#[derive(Deserialize)]
struct WebhookEvent {
    event: String,
    room: Option<WebhookRoom>,
    participant: Option<WebhookParticipant>,
    #[serde(rename = "createdAt", default, deserialize_with = "protobuf_int64")]
    created_at: Option<i64>,
}

/// LiveKit sends protobuf JSON, where a 64-bit integer is a string. A plain
/// number is also valid in that format.
fn protobuf_int64<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<i64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Int64 {
        Number(i64),
        Text(String),
    }
    match Option::<Int64>::deserialize(input)? {
        None => Ok(None),
        Some(Int64::Number(value)) => Ok(Some(value)),
        Some(Int64::Text(value)) => value.parse().map(Some).map_err(serde::de::Error::custom),
    }
}

/// Verifies LiveKit's webhook authorization: an HS256 JWT signed with the API
/// secret whose `sha256` claim commits to the exact request body.
fn webhook_is_authentic(config: &crate::VoiceConfig, headers: &HeaderMap, body: &[u8]) -> bool {
    use base64::engine::general_purpose::STANDARD;
    use sha2::Digest;
    let Some(token) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let token = token.strip_prefix("Bearer ").unwrap_or(token);
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let header_ok = URL_SAFE_NO_PAD
        .decode(header)
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .is_some_and(|value| value.get("alg").and_then(|alg| alg.as_str()) == Some("HS256"));
    let Ok(signature) = URL_SAFE_NO_PAD.decode(signature) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(config.api_secret.as_bytes()) else {
        return false;
    };
    mac.update(header.as_bytes());
    mac.update(b".");
    mac.update(payload.as_bytes());
    if !header_ok || mac.verify_slice(&signature).is_err() {
        return false;
    }
    let Some(claims) = URL_SAFE_NO_PAD
        .decode(payload)
        .ok()
        .and_then(|raw| serde_json::from_slice::<WebhookClaims>(&raw).ok())
    else {
        return false;
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    claims.iss == config.api_key
        && claims
            .exp
            .is_none_or(|exp| exp + WEBHOOK_CLOCK_SKEW_SECS > now)
        && claims
            .nbf
            .is_none_or(|nbf| nbf - WEBHOOK_CLOCK_SKEW_SECS <= now)
        && claims.sha256.as_deref() == Some(STANDARD.encode(Sha256::digest(body)).as_str())
}

/// `POST /webhooks/livekit`: LiveKit reports room activity so call duration
/// reflects the audio session rather than the invitation. Unsigned or
/// mismatching requests are rejected before the body is interpreted.
pub async fn livekit_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<axum::http::StatusCode, ApiError> {
    use rustchat_application::ports::VoiceRoomEvent;
    let config = state
        .voice
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    if !webhook_is_authentic(config, &headers, &body) {
        return Err(rustchat_application::error::AppError::Unauthenticated.into());
    }
    let notifications = state
        .notifications
        .as_ref()
        .ok_or(rustchat_application::error::AppError::VoiceUnavailable)?;
    let event: WebhookEvent = serde_json::from_slice(&body)
        .map_err(|_| ApiError::BadRequest(axum::http::StatusCode::BAD_REQUEST))?;
    // Only conversation call rooms matter; community voice channels are not calls.
    let conversation = event
        .room
        .as_ref()
        .and_then(|room| room.name.strip_prefix("rustchat-conv-"))
        .and_then(|raw| Uuid::parse_str(raw).ok())
        .map(ConversationId::from_uuid);
    let Some(conversation) = conversation else {
        return Ok(axum::http::StatusCode::NO_CONTENT);
    };
    let now = time::OffsetDateTime::now_utc();
    let at = event
        .created_at
        .and_then(|secs| time::OffsetDateTime::from_unix_timestamp(secs).ok())
        .map_or(now, |at| at.min(now));
    let user = event
        .participant
        .as_ref()
        .and_then(|participant| Uuid::parse_str(&participant.identity).ok())
        .map(rustchat_domain::identity::UserId::from_uuid);
    let recorded = match (event.event.as_str(), user) {
        ("participant_joined", Some(user)) => Some(VoiceRoomEvent::ParticipantJoined {
            conversation,
            user,
            at,
        }),
        ("participant_left", Some(user)) => Some(VoiceRoomEvent::ParticipantLeft {
            conversation,
            user,
            at,
        }),
        ("room_finished", _) => Some(VoiceRoomEvent::RoomFinished { conversation, at }),
        _ => None,
    };
    if let Some(recorded) = recorded {
        notifications.record_voice_room_event(recorded).await?;
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}
