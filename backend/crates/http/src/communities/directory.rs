//! Creating, listing, updating, transferring and deleting communities.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rustchat_domain::identity::UserId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{CommunityDto, CommunityEnvelope, community_id};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateCommunity {
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateCommunity {
    name: String,
    description: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferOwnership {
    new_owner_id: Uuid,
    confirm: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmAction {
    confirm: bool,
}

#[derive(Serialize)]
pub(crate) struct CommunitiesEnvelope {
    communities: Vec<CommunityDto>,
}

pub async fn create(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ApiJson(body): ApiJson<CreateCommunity>,
) -> Result<(StatusCode, Json<CommunityEnvelope>), ApiError> {
    let community = state
        .communities
        .create(auth.user.id, &body.name, &body.description)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(CommunityEnvelope {
            community: community.into(),
        }),
    ))
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<CommunitiesEnvelope>, ApiError> {
    let communities = state
        .communities
        .list(auth.user.id)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(CommunitiesEnvelope { communities }))
}

pub async fn update_settings(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateCommunity>,
) -> Result<Json<CommunityEnvelope>, ApiError> {
    let community = state
        .communities
        .update_settings(
            auth.user.id,
            community_id(&raw)?,
            &body.name,
            &body.description,
        )
        .await?;
    Ok(Json(CommunityEnvelope {
        community: community.into(),
    }))
}

pub async fn transfer_ownership(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<TransferOwnership>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .transfer_ownership(
            auth.user.id,
            community_id(&raw)?,
            UserId::from_uuid(body.new_owner_id),
            body.confirm,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_community(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<ConfirmAction>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .delete_community(auth.user.id, community_id(&raw)?, body.confirm)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
