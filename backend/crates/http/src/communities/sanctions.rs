//! Bans and timeouts.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_domain::identity::UserId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{community_id, publish_community_event};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BanMember {
    duration_seconds: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetTimeout {
    duration_seconds: i64,
}

#[derive(Serialize)]
pub struct TimeoutDto {
    user_id: Uuid,
    username: String,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: time::OffsetDateTime,
}

pub async fn set_timeout(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_user)): Path<(String, String)>,
    ApiJson(body): ApiJson<SetTimeout>,
) -> Result<StatusCode, ApiError> {
    let user = Uuid::parse_str(&raw_user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    state
        .communities
        .set_timeout(
            auth.user.id,
            community_id(&raw_community)?,
            user,
            body.duration_seconds,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn clear_timeout(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_user)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let user = Uuid::parse_str(&raw_user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    state
        .communities
        .clear_timeout(auth.user.id, community_id(&raw_community)?, user)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct TimeoutListParams {
    search: Option<String>,
    within_hours: Option<i32>,
    after: Option<String>,
    limit: Option<usize>,
}

pub async fn list_timeouts(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(params): Query<TimeoutListParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use rustchat_application::ports::{ReportCursor, TimeoutQuery};
    let search = params.search.unwrap_or_default().trim().to_owned();
    let limit = params.limit.unwrap_or(100);
    if search.chars().count() > 64
        || !(1..=100).contains(&limit)
        || params
            .within_hours
            .is_some_and(|hours| !(1..=672).contains(&hours))
    {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let after = params
        .after
        .as_deref()
        .map(|value| {
            ReportCursor::decode(value).ok_or(ApiError::BadRequest(StatusCode::BAD_REQUEST))
        })
        .transpose()?;
    let page = state
        .communities
        .list_timeouts(
            auth.user.id,
            community_id(&raw)?,
            TimeoutQuery {
                search,
                within_hours: params.within_hours,
                after,
                limit,
            },
        )
        .await?;
    let next_cursor = page.next_cursor.map(|cursor| cursor.encode());
    let timeouts: Vec<TimeoutDto> = page
        .timeouts
        .into_iter()
        .map(|t| TimeoutDto {
            user_id: t.user_id,
            username: t.username,
            expires_at: t.expires_at,
        })
        .collect();
    Ok(Json(
        serde_json::json!({ "timeouts":timeouts, "next_cursor": next_cursor }),
    ))
}

#[derive(Serialize)]
pub struct BanDto {
    user_id: Uuid,
    username: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at: Option<time::OffsetDateTime>,
}

pub async fn ban_member(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_user)): Path<(String, String)>,
    ApiJson(body): ApiJson<BanMember>,
) -> Result<StatusCode, ApiError> {
    let community = community_id(&raw_community)?;
    let user = Uuid::parse_str(&raw_user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    state
        .communities
        .ban_member(auth.user.id, community, user, body.duration_seconds)
        .await?;
    publish_community_event(&state, community, "members.updated");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct BanListParams {
    kind: Option<String>,
    search: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

pub async fn list_bans(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(params): Query<BanListParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use rustchat_application::ports::{BanKind, BanQuery, ReportCursor};
    let kind = match params.kind.as_deref() {
        None | Some("all") => BanKind::All,
        Some("permanent") => BanKind::Permanent,
        Some("temporary") => BanKind::Temporary,
        _ => return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST)),
    };
    let search = params.search.unwrap_or_default().trim().to_owned();
    let limit = params.limit.unwrap_or(100);
    if search.chars().count() > 64 || !(1..=100).contains(&limit) {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let after = params
        .after
        .as_deref()
        .map(|value| {
            ReportCursor::decode(value).ok_or(ApiError::BadRequest(StatusCode::BAD_REQUEST))
        })
        .transpose()?;
    let page = state
        .communities
        .list_bans(
            auth.user.id,
            community_id(&raw)?,
            BanQuery {
                kind,
                search,
                after,
                limit,
            },
        )
        .await?;
    let next_cursor = page.next_cursor.map(|c| c.encode());
    let bans: Vec<BanDto> = page
        .bans
        .into_iter()
        .map(|b| BanDto {
            user_id: b.user_id,
            username: b.username,
            created_at: b.created_at,
            expires_at: b.expires_at,
        })
        .collect();
    Ok(Json(
        serde_json::json!({ "bans": bans, "next_cursor": next_cursor }),
    ))
}

pub async fn unban_member(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw_community, raw_user)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let user = Uuid::parse_str(&raw_user)
        .map(UserId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    state
        .communities
        .unban_member(auth.user.id, community_id(&raw_community)?, user)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
