//! Roles and channel permission overrides.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rustchat_domain::{
    community::Role,
    identity::{ChannelId, RoleId, UserId},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{community_id, publish_community_event};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRole {
    name: String,
    permissions: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRole {
    name: String,
    permissions: u64,
    position: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionOverride {
    allow: u64,
    deny: u64,
    expected_revision: Option<i64>,
}

#[derive(Serialize)]
pub(crate) struct RoleDto {
    id: Uuid,
    community_id: Uuid,
    name: String,
    position: i32,
    permissions: u64,
    is_default: bool,
}

impl From<Role> for RoleDto {
    fn from(value: Role) -> Self {
        Self {
            id: value.id.as_uuid(),
            community_id: value.community_id.as_uuid(),
            name: value.name,
            position: value.position,
            permissions: value.permissions,
            is_default: value.is_default,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct RolesEnvelope {
    roles: Vec<RoleDto>,
}

pub async fn roles(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<RolesEnvelope>, ApiError> {
    let roles = state
        .communities
        .roles(auth.user.id, community_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(RolesEnvelope { roles }))
}

pub async fn create_role(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<CreateRole>,
) -> Result<(StatusCode, Json<RoleEnvelope>), ApiError> {
    let role = state
        .communities
        .create_role(
            auth.user.id,
            community_id(&raw)?,
            &body.name,
            body.permissions,
        )
        .await?;
    publish_community_event(&state, role.community_id, "members.updated");
    Ok((
        StatusCode::CREATED,
        Json(RoleEnvelope { role: role.into() }),
    ))
}

pub async fn update_role(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, raw_role)): Path<(String, String)>,
    ApiJson(body): ApiJson<UpdateRole>,
) -> Result<Json<RoleEnvelope>, ApiError> {
    let role = Uuid::parse_str(&raw_role)
        .map(RoleId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let role = state
        .communities
        .update_role(
            auth.user.id,
            community_id(&community)?,
            role,
            &body.name,
            body.permissions,
            body.position,
        )
        .await?;
    publish_community_event(&state, role.community_id, "members.updated");
    Ok(Json(RoleEnvelope { role: role.into() }))
}

pub async fn delete_role(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, raw_role)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let role = Uuid::parse_str(&raw_role)
        .map(RoleId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community_id = community_id(&community)?;
    state
        .communities
        .delete_role(auth.user.id, community_id, role)
        .await?;
    publish_community_event(&state, community_id, "members.updated");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(crate) struct RoleEnvelope {
    role: RoleDto,
}

pub async fn assign_role(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, user, role)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let user = Uuid::parse_str(&user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let role = Uuid::parse_str(&role)
        .map(RoleId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community_id = community_id(&community)?;
    state
        .communities
        .assign_role(auth.user.id, community_id, user, role)
        .await?;
    publish_community_event(&state, community_id, "members.updated");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_role(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, user, role)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let user = Uuid::parse_str(&user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let role = Uuid::parse_str(&role)
        .map(RoleId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community_id = community_id(&community)?;
    state
        .communities
        .remove_role(auth.user.id, community_id, user, role)
        .await?;
    publish_community_event(&state, community_id, "members.updated");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct MemberRoleIds {
    role_ids: Vec<Uuid>,
}

pub async fn member_role_ids(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, user)): Path<(String, String)>,
) -> Result<Json<MemberRoleIds>, ApiError> {
    let user = Uuid::parse_str(&user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let role_ids = state
        .communities
        .member_role_ids(auth.user.id, community_id(&community)?, user)
        .await?;
    Ok(Json(MemberRoleIds { role_ids }))
}

#[derive(Serialize)]
pub struct ChannelOverrideResponse {
    allow: u64,
    deny: u64,
    revision: i64,
}

pub async fn get_channel_override(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((channel, role)): Path<(String, String)>,
) -> Result<Json<ChannelOverrideResponse>, ApiError> {
    let channel = Uuid::parse_str(&channel)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let role = Uuid::parse_str(&role)
        .map(RoleId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let (allow, deny, revision) = state
        .communities
        .channel_override(auth.user.id, channel, role)
        .await?;
    Ok(Json(ChannelOverrideResponse {
        allow,
        deny,
        revision,
    }))
}

pub async fn set_channel_override(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((channel, role)): Path<(String, String)>,
    ApiJson(body): ApiJson<PermissionOverride>,
) -> Result<StatusCode, ApiError> {
    let channel = Uuid::parse_str(&channel)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let role = Uuid::parse_str(&role)
        .map(RoleId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community = state
        .communities
        .set_channel_override(
            auth.user.id,
            channel,
            role,
            body.allow,
            body.deny,
            body.expected_revision,
        )
        .await?;
    publish_community_event(&state, community, "channels.updated");
    Ok(StatusCode::NO_CONTENT)
}
