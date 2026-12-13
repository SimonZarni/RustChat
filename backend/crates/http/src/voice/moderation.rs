//! Moderators stopping and allowing video in community voice channels.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rustchat_application::{error::AppError, ports::VoiceRooms};
use rustchat_domain::identity::{ChannelId, UserId};
use serde::Serialize;
use std::sync::Arc;
use uuid::Uuid;

use crate::{ApiError, AppState, auth::AuthUser};

#[derive(Serialize)]
pub struct Restrictions {
    can_moderate: bool,
    members: Vec<Restricted>,
}

#[derive(Serialize)]
struct Restricted {
    user_id: Uuid,
    username: String,
}

fn rooms(state: &AppState) -> Result<Arc<dyn VoiceRooms>, ApiError> {
    Ok(state
        .voice_rooms
        .clone()
        .ok_or(AppError::VoiceUnavailable)?)
}

pub async fn video_restrictions(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(channel): Path<Uuid>,
) -> Result<Json<Restrictions>, ApiError> {
    let found = state
        .communities
        .video_restrictions(auth.user.id, ChannelId::from_uuid(channel))
        .await?;
    Ok(Json(Restrictions {
        can_moderate: found.can_moderate,
        members: found
            .members
            .into_iter()
            .map(|member| Restricted {
                user_id: member.user_id.as_uuid(),
                username: member.username,
            })
            .collect(),
    }))
}

pub async fn restrict_video(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((channel, member)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let rooms = rooms(&state)?;
    state
        .communities
        .restrict_video(
            auth.user.id,
            ChannelId::from_uuid(channel),
            UserId::from_uuid(member),
            rooms.as_ref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn restore_video(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((channel, member)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let rooms = rooms(&state)?;
    state
        .communities
        .restore_video(
            auth.user.id,
            ChannelId::from_uuid(channel),
            UserId::from_uuid(member),
            state.video_enabled,
            rooms.as_ref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
