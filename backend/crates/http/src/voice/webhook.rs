//! `POST /webhooks/livekit`: what the voice server reports about its rooms.

use axum::{body::Bytes, extract::State, http::HeaderMap, http::StatusCode};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, Mac, digest::KeyInit};
use rustchat_application::{communities::VoiceRoomName, error::AppError, ports::VoiceRoomEvent};
use rustchat_domain::identity::{ConversationId, UserId};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{ApiError, AppState};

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
struct WebhookTrack {
    #[serde(default)]
    source: String,
}

#[derive(Deserialize)]
struct WebhookEvent {
    event: String,
    room: Option<WebhookRoom>,
    participant: Option<WebhookParticipant>,
    track: Option<WebhookTrack>,
    #[serde(rename = "createdAt", default, deserialize_with = "protobuf_int64")]
    created_at: Option<i64>,
}

impl WebhookEvent {
    fn room(&self) -> Option<VoiceRoomName> {
        VoiceRoomName::parse(&self.room.as_ref()?.name)
    }

    fn user(&self) -> Option<UserId> {
        let identity = &self.participant.as_ref()?.identity;
        Uuid::parse_str(identity).ok().map(UserId::from_uuid)
    }

    fn published_video(&self) -> bool {
        self.event == "track_published"
            && self
                .track
                .as_ref()
                .is_some_and(|track| matches!(track.source.as_str(), "CAMERA" | "SCREEN_SHARE"))
    }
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

/// Stops the newest video in a room that is over its limit.
async fn limit_video(state: &AppState, event: &WebhookEvent) -> Result<(), ApiError> {
    let (Some(room), Some(user), Some(rooms)) = (event.room(), event.user(), &state.voice_rooms)
    else {
        return Ok(());
    };
    state
        .communities
        .enforce_video_limit(room, user, state.video_limit, rooms.as_ref())
        .await?;
    Ok(())
}

/// The call history entry for an event in a conversation's room, if it has one.
fn call_event(event: &WebhookEvent, conversation: ConversationId) -> Option<VoiceRoomEvent> {
    let now = time::OffsetDateTime::now_utc();
    let at = event
        .created_at
        .and_then(|secs| time::OffsetDateTime::from_unix_timestamp(secs).ok())
        .map_or(now, |at| at.min(now));
    match (event.event.as_str(), event.user()) {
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
    }
}

/// LiveKit reports room activity so that call duration reflects the audio
/// session, and so that a room's video limit holds. Unsigned or mismatching
/// requests are rejected before the body is interpreted.
pub async fn livekit_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let config = state.voice.as_ref().ok_or(AppError::VoiceUnavailable)?;
    if !webhook_is_authentic(config, &headers, &body) {
        return Err(AppError::Unauthenticated.into());
    }
    let event: WebhookEvent =
        serde_json::from_slice(&body).map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    if event.published_video() {
        limit_video(&state, &event).await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    // Only conversation rooms are calls; community voice channels have no history.
    let Some(VoiceRoomName::Conversation(conversation)) = event.room() else {
        return Ok(StatusCode::NO_CONTENT);
    };
    if let Some(recorded) = call_event(&event, conversation) {
        let notifications = state
            .notifications
            .as_ref()
            .ok_or(AppError::VoiceUnavailable)?;
        notifications.record_voice_room_event(recorded).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
