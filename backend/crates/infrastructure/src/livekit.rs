//! The parts of LiveKit's server API used to stop video in a room.

use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac, digest::KeyInit};
use rustchat_application::{communities::MediaSource, error::AppError, ports::VoiceRooms};
use rustchat_domain::identity::UserId;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Each request carries its own credential, which only has to outlive it.
const TOKEN_TTL_SECS: i64 = 60;

pub struct LiveKitRooms {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    api_secret: String,
}

#[derive(Deserialize)]
struct ParticipantList {
    #[serde(default)]
    participants: Vec<Participant>,
}

#[derive(Deserialize)]
struct Participant {
    #[serde(default)]
    tracks: Vec<PublishedTrack>,
}

#[derive(Deserialize)]
struct PublishedTrack {
    #[serde(default)]
    source: String,
}

impl LiveKitRooms {
    /// `base_url` is the server's HTTP address, such as `http://livekit:7880`.
    pub fn new(base_url: &str, api_key: &str, api_secret: &str) -> Result<Self, AppError> {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(AppError::internal)?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
            api_secret: api_secret.to_owned(),
        })
    }

    /// A credential that administers one room and nothing else.
    fn room_admin_token(&self, room: &str) -> Result<String, AppError> {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let claims = json!({
            "iss": self.api_key,
            "nbf": now - 5,
            "exp": now + TOKEN_TTL_SECS,
            "video": { "roomAdmin": true, "room": room },
        });
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signing_input = format!("{header}.{payload}");
        let mut mac = Hmac::<Sha256>::new_from_slice(self.api_secret.as_bytes())
            .map_err(AppError::internal)?;
        mac.update(signing_input.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        Ok(format!("{signing_input}.{signature}"))
    }

    /// Calls a `RoomService` method. `None` means the room or participant is gone.
    async fn call(
        &self,
        method: &str,
        room: &str,
        body: Value,
    ) -> Result<Option<Vec<u8>>, AppError> {
        let url = format!("{}/twirp/livekit.RoomService/{method}", self.base_url);
        let response = self
            .client
            .post(url)
            .bearer_auth(self.room_admin_token(room)?)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(unreachable)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response = response.error_for_status().map_err(unreachable)?;
        let body = response.bytes().await.map_err(unreachable)?;
        Ok(Some(body.to_vec()))
    }
}

fn unreachable(error: reqwest::Error) -> AppError {
    AppError::VoiceServerUnreachable(error.to_string())
}

/// LiveKit's `TrackSource` names.
fn source_name(source: MediaSource) -> &'static str {
    match source {
        MediaSource::Microphone => "MICROPHONE",
        MediaSource::Camera => "CAMERA",
        MediaSource::ScreenShare => "SCREEN_SHARE",
    }
}

#[async_trait]
impl VoiceRooms for LiveKitRooms {
    async fn set_publish_sources(
        &self,
        room: &str,
        user: UserId,
        sources: &[MediaSource],
    ) -> Result<(), AppError> {
        // LiveKit reads an empty list as "every source", the opposite of the intent.
        if sources.is_empty() {
            return Err(AppError::internal("refusing to grant every source"));
        }
        let names: Vec<_> = sources.iter().copied().map(source_name).collect();
        let body = json!({
            "room": room,
            "identity": user.as_uuid().to_string(),
            "permission": {
                "canSubscribe": true,
                "canPublish": true,
                "canPublishData": false,
                "canPublishSources": names,
            },
        });
        self.call("UpdateParticipant", room, body).await?;
        Ok(())
    }

    async fn video_streams(&self, room: &str) -> Result<u32, AppError> {
        let Some(body) = self
            .call("ListParticipants", room, json!({ "room": room }))
            .await?
        else {
            return Ok(0);
        };
        let list: ParticipantList = serde_json::from_slice(&body).map_err(AppError::internal)?;
        let streams = list
            .participants
            .iter()
            .flat_map(|participant| &participant.tracks)
            .filter(|track| matches!(track.source.as_str(), "CAMERA" | "SCREEN_SHARE"))
            .count();
        u32::try_from(streams).map_err(AppError::internal)
    }
}

#[cfg(test)]
mod tests;
