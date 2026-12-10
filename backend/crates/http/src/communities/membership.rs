//! Members, invites, joining and join controls.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_domain::identity::{InviteId, RoleId, User, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{
    CommunityEnvelope, community_id, publish_community_event, publish_community_notification,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinCommunity {
    invite_code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateInvite {
    ttl_seconds: Option<i64>,
    max_uses: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinControlsRequest {
    join_limit: i32,
    pause_seconds: i32,
}

#[derive(Serialize)]
pub struct JoinControlsDto {
    join_limit: i32,
    pause_seconds: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    paused_until: Option<time::OffsetDateTime>,
}

pub async fn get_join_controls(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<JoinControlsDto>, ApiError> {
    let settings = state
        .communities
        .get_join_controls(auth.user.id, community_id(&raw)?)
        .await?;
    Ok(Json(JoinControlsDto {
        join_limit: settings.join_limit,
        pause_seconds: settings.pause_seconds,
        paused_until: settings.paused_until,
    }))
}

pub async fn set_join_controls(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<JoinControlsRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .set_join_controls(
            auth.user.id,
            community_id(&raw)?,
            rustchat_application::ports::JoinControls {
                join_limit: body.join_limit,
                pause_seconds: body.pause_seconds,
                paused_until: None,
            },
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(crate) struct InviteDto {
    id: Uuid,
    community_id: Uuid,
    created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at: Option<time::OffsetDateTime>,
    max_uses: Option<i32>,
    use_count: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    revoked_at: Option<time::OffsetDateTime>,
}

#[derive(Serialize)]
pub(crate) struct InvitesEnvelope {
    invites: Vec<InviteDto>,
}

#[derive(Serialize)]
pub(crate) struct UserDto {
    id: Uuid,
    username: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
}

impl From<User> for UserDto {
    fn from(value: User) -> Self {
        Self {
            id: value.id.as_uuid(),
            username: value.username.to_string(),
            created_at: value.created_at,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct MembersEnvelope {
    members: Vec<UserDto>,
}

#[derive(Serialize)]
pub(crate) struct InviteEnvelope {
    invite_code: String,
}

pub async fn members(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<MembersEnvelope>, ApiError> {
    let members = state
        .communities
        .members(auth.user.id, community_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(MembersEnvelope { members }))
}

#[derive(Deserialize)]
pub struct MemberSearchParams {
    q: Option<String>,
    role_id: Option<Uuid>,
    status: Option<String>,
    after_username: Option<String>,
    after_id: Option<Uuid>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub struct MemberSearchItem {
    #[serde(flatten)]
    user: UserDto,
    timed_out: Option<bool>,
}

#[derive(Serialize)]
pub struct MemberSearchCursor {
    username: String,
    id: Uuid,
}

#[derive(Serialize)]
pub struct MemberSearchEnvelope {
    members: Vec<MemberSearchItem>,
    next_cursor: Option<MemberSearchCursor>,
    can_manage_members: bool,
}

pub async fn search_members(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(params): Query<MemberSearchParams>,
) -> Result<Json<MemberSearchEnvelope>, ApiError> {
    let timed_out = match params.status.as_deref() {
        None | Some("all") => false,
        Some("timed_out") => true,
        _ => return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST)),
    };
    let after = match (params.after_username, params.after_id) {
        (None, None) => None,
        (Some(name), Some(id))
            if !name.is_empty()
                && name.chars().count() <= 32
                && !name.chars().any(char::is_control) =>
        {
            Some((name, id))
        }
        _ => return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST)),
    };
    let limit = params.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let page = state
        .communities
        .search_members(
            auth.user.id,
            community_id(&raw)?,
            rustchat_application::ports::CommunityMemberQuery {
                search: params.q.unwrap_or_default(),
                role_id: params.role_id.map(RoleId::from_uuid),
                timed_out,
                after,
                limit,
            },
        )
        .await?;
    Ok(Json(MemberSearchEnvelope {
        members: page
            .members
            .into_iter()
            .map(|item| MemberSearchItem {
                user: item.user.into(),
                timed_out: item.timed_out,
            })
            .collect(),
        next_cursor: page
            .next_cursor
            .map(|(username, id)| MemberSearchCursor { username, id }),
        can_manage_members: page.can_manage_members,
    }))
}

pub async fn leave(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<StatusCode, ApiError> {
    let community = community_id(&raw)?;
    state.communities.leave(auth.user.id, community).await?;
    publish_community_notification(&state, community, auth.user.id, "member_left").await?;
    publish_community_event(&state, community, "members.updated");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_member(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_user)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let member = Uuid::parse_str(&raw_user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community = community_id(&raw_community)?;
    state
        .communities
        .remove_member(auth.user.id, community, member)
        .await?;
    publish_community_notification(&state, community, auth.user.id, "member_removed").await?;
    publish_community_event(&state, community, "members.updated");
    Ok(StatusCode::NO_CONTENT)
}

pub async fn create_invite(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<CreateInvite>,
) -> Result<(StatusCode, Json<InviteEnvelope>), ApiError> {
    let code = state
        .communities
        .create_invite(
            auth.user.id,
            community_id(&raw)?,
            body.ttl_seconds,
            body.max_uses,
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(InviteEnvelope { invite_code: code }),
    ))
}

pub async fn list_invites(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<InvitesEnvelope>, ApiError> {
    let invites = state
        .communities
        .list_invites(auth.user.id, community_id(&raw)?)
        .await?;
    Ok(Json(InvitesEnvelope {
        invites: invites
            .into_iter()
            .map(|invite| InviteDto {
                id: invite.id.as_uuid(),
                community_id: invite.community_id.as_uuid(),
                created_by: invite.created_by.as_uuid(),
                created_at: invite.created_at,
                expires_at: invite.expires_at,
                max_uses: invite.max_uses,
                use_count: invite.use_count,
                revoked_at: invite.revoked_at,
            })
            .collect(),
    }))
}

pub async fn revoke_invite_by_id(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw, invite)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let invite = Uuid::parse_str(&invite)
        .map(InviteId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let community = community_id(&raw)?;
    state
        .communities
        .revoke_invite_by_id(auth.user.id, community, invite)
        .await?;
    publish_community_event(&state, community, "invites.updated");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevokeInvite {
    invite_code: String,
}

pub async fn revoke_invite(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<RevokeInvite>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .revoke_invite(auth.user.id, community_id(&raw)?, &body.invite_code)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn join(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ApiJson(body): ApiJson<JoinCommunity>,
) -> Result<(StatusCode, Json<CommunityEnvelope>), ApiError> {
    let community = state
        .communities
        .join(auth.user.id, &body.invite_code)
        .await?;
    publish_community_notification(&state, community.id, auth.user.id, "member_joined").await?;
    publish_community_event(&state, community.id, "members.updated");
    Ok((
        StatusCode::OK,
        Json(CommunityEnvelope {
            community: community.into(),
        }),
    ))
}
