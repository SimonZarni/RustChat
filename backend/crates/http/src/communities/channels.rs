//! Channels, categories and slow mode.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rustchat_domain::{
    community::{Category, Channel, ChannelType},
    identity::{CategoryId, ChannelId},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{community_id, publish_community_event, publish_community_notification};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateChannel {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    category_id: Option<Uuid>,
    #[serde(default)]
    channel_type: ChannelType,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateChannel {
    name: String,
    description: String,
    read_only: bool,
    position: i32,
    #[serde(default)]
    category_id: Option<Option<Uuid>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlowModeRequest {
    seconds: i32,
}

#[derive(Serialize)]
pub struct SlowModeDto {
    seconds: i32,
}

pub async fn get_slow_mode(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_channel)): Path<(String, String)>,
) -> Result<Json<SlowModeDto>, ApiError> {
    let channel = Uuid::parse_str(&raw_channel)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let seconds = state
        .communities
        .get_slow_mode(auth.user.id, community_id(&raw_community)?, channel)
        .await?;
    Ok(Json(SlowModeDto { seconds }))
}

pub async fn set_slow_mode(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_channel)): Path<(String, String)>,
    ApiJson(body): ApiJson<SlowModeRequest>,
) -> Result<StatusCode, ApiError> {
    let channel = Uuid::parse_str(&raw_channel)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community = community_id(&raw_community)?;
    state
        .communities
        .set_slow_mode(auth.user.id, community, channel, body.seconds)
        .await?;
    publish_community_event(&state, community, "channels.updated");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateCategory {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateCategory {
    name: String,
    position: i32,
}

#[derive(Serialize)]
pub(crate) struct ChannelDto {
    id: Uuid,
    community_id: Uuid,
    conversation_id: Uuid,
    category_id: Option<Uuid>,
    channel_type: ChannelType,
    name: String,
    description: String,
    position: i32,
    read_only: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
}

impl From<Channel> for ChannelDto {
    fn from(value: Channel) -> Self {
        Self {
            id: value.id.as_uuid(),
            community_id: value.community_id.as_uuid(),
            conversation_id: value.conversation_id.as_uuid(),
            category_id: value.category_id.map(|id| id.as_uuid()),
            channel_type: value.channel_type,
            name: value.name,
            description: value.description,
            position: value.position,
            read_only: value.read_only,
            created_at: value.created_at,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct CategoryDto {
    id: Uuid,
    community_id: Uuid,
    name: String,
    position: i32,
}

impl From<Category> for CategoryDto {
    fn from(value: Category) -> Self {
        Self {
            id: value.id.as_uuid(),
            community_id: value.community_id.as_uuid(),
            name: value.name,
            position: value.position,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct CategoriesEnvelope {
    categories: Vec<CategoryDto>,
}

#[derive(Serialize)]
pub(crate) struct CategoryEnvelope {
    category: CategoryDto,
}

#[derive(Serialize)]
pub(crate) struct ChannelsEnvelope {
    channels: Vec<ChannelDto>,
}

pub async fn channels(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<ChannelsEnvelope>, ApiError> {
    let channels = state
        .communities
        .channels(auth.user.id, community_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(ChannelsEnvelope { channels }))
}

pub async fn categories(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<CategoriesEnvelope>, ApiError> {
    let categories = state
        .communities
        .categories(auth.user.id, community_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(CategoriesEnvelope { categories }))
}

pub async fn create_category(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<CreateCategory>,
) -> Result<(StatusCode, Json<CategoryEnvelope>), ApiError> {
    let community = community_id(&raw)?;
    let category = state
        .communities
        .create_category(auth.user.id, community, &body.name)
        .await?;
    publish_community_event(&state, community, "channels.updated");
    Ok((
        StatusCode::CREATED,
        Json(CategoryEnvelope {
            category: category.into(),
        }),
    ))
}

pub async fn update_category(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((_, raw)): Path<(String, String)>,
    ApiJson(body): ApiJson<UpdateCategory>,
) -> Result<Json<CategoryEnvelope>, ApiError> {
    let id = Uuid::parse_str(&raw)
        .map(CategoryId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let category = state
        .communities
        .update_category(auth.user.id, id, &body.name, body.position)
        .await?;
    publish_community_event(&state, category.community_id, "channels.updated");
    Ok(Json(CategoryEnvelope {
        category: category.into(),
    }))
}

pub async fn delete_category(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let id = Uuid::parse_str(&raw)
        .map(CategoryId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community = community_id(&raw_community)?;
    state.communities.delete_category(auth.user.id, id).await?;
    publish_community_event(&state, community, "channels.updated");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn create_channel(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<CreateChannel>,
) -> Result<(StatusCode, Json<ChannelEnvelope>), ApiError> {
    let channel = state
        .communities
        .create_channel(
            auth.user.id,
            community_id(&raw)?,
            &body.name,
            &body.description,
            body.category_id.map(CategoryId::from_uuid),
            body.read_only,
            body.channel_type,
        )
        .await?;
    publish_community_notification(
        &state,
        channel.community_id,
        auth.user.id,
        "channel_created",
    )
    .await?;
    publish_community_event(&state, channel.community_id, "channels.updated");
    Ok((
        StatusCode::CREATED,
        Json(ChannelEnvelope {
            channel: channel.into(),
        }),
    ))
}

pub async fn update_channel(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((_, raw)): Path<(String, String)>,
    ApiJson(body): ApiJson<UpdateChannel>,
) -> Result<Json<ChannelEnvelope>, ApiError> {
    let id = Uuid::parse_str(&raw)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let channel = state
        .communities
        .update_channel(
            auth.user.id,
            id,
            &body.name,
            &body.description,
            body.category_id.map(|id| id.map(CategoryId::from_uuid)),
            body.read_only,
            body.position,
        )
        .await?;
    publish_community_notification(
        &state,
        channel.community_id,
        auth.user.id,
        "channel_updated",
    )
    .await?;
    publish_community_event(&state, channel.community_id, "channels.updated");
    Ok(Json(ChannelEnvelope {
        channel: channel.into(),
    }))
}

pub async fn delete_channel(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let id = Uuid::parse_str(&raw)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community = community_id(&raw_community)?;
    state.communities.delete_channel(auth.user.id, id).await?;
    publish_community_notification(&state, community, auth.user.id, "channel_deleted").await?;
    publish_community_event(&state, community, "channels.updated");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(crate) struct ChannelEnvelope {
    channel: ChannelDto,
}
