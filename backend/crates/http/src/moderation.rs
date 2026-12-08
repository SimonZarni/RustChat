//! Moderator notes, moderation history and the moderation member search.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_application::ports::{
    EscalationSettings, EscalationSuggestions, ModerationCategory, ModerationHistoryQuery,
    ModerationSubjectQuery, REPEAT_EVENT_MINIMUM, ReportCursor,
};
use rustchat_domain::identity::{CommunityId, UserId};
use serde::Deserialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

fn bad_request() -> ApiError {
    ApiError::BadRequest(StatusCode::BAD_REQUEST)
}

fn uuid(raw: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(raw).map_err(|_| bad_request())
}

fn community_and_member(community: &str, member: &str) -> Result<(CommunityId, UserId), ApiError> {
    Ok((
        CommunityId::from_uuid(uuid(community)?),
        UserId::from_uuid(uuid(member)?),
    ))
}

fn cursor(raw: Option<&str>) -> Result<Option<ReportCursor>, ApiError> {
    raw.map(|value| ReportCursor::decode(value).ok_or_else(bad_request))
        .transpose()
}

fn instant(raw: Option<&str>) -> Result<Option<OffsetDateTime>, ApiError> {
    raw.map(|value| OffsetDateTime::parse(value, &Rfc3339).map_err(|_| bad_request()))
        .transpose()
}

fn page_size(limit: Option<usize>) -> Result<usize, ApiError> {
    let limit = limit.unwrap_or(50);
    (1..=100)
        .contains(&limit)
        .then_some(limit)
        .ok_or_else(bad_request)
}

#[derive(Deserialize)]
pub struct HistoryParams {
    category: Option<String>,
    since: Option<String>,
    until: Option<String>,
    before: Option<String>,
    limit: Option<usize>,
}

pub async fn history(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, member)): Path<(String, String)>,
    Query(params): Query<HistoryParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (community, member) = community_and_member(&community, &member)?;
    let category = match params.category.as_deref() {
        None | Some("all") => None,
        Some("reports") => Some(ModerationCategory::Reports),
        Some("bans") => Some(ModerationCategory::Bans),
        Some("timeouts") => Some(ModerationCategory::Timeouts),
        Some("removals") => Some(ModerationCategory::Removals),
        Some("spam") => Some(ModerationCategory::Spam),
        _ => return Err(bad_request()),
    };
    let query = ModerationHistoryQuery {
        category,
        since: instant(params.since.as_deref())?,
        until: instant(params.until.as_deref())?,
        before: cursor(params.before.as_deref())?,
        limit: page_size(params.limit)?,
    };
    let page = state
        .communities
        .moderation_history(auth.user.id, community, member, query)
        .await?;
    Ok(Json(serde_json::json!({
        "entries": page.entries,
        "next_cursor": page.next_cursor.map(ReportCursor::encode),
    })))
}

#[derive(Deserialize)]
pub struct SubjectParams {
    q: Option<String>,
    after_username: Option<String>,
    after_id: Option<Uuid>,
    limit: Option<usize>,
}

pub async fn search_members(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<String>,
    Query(params): Query<SubjectParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let after = match (params.after_username, params.after_id) {
        (None, None) => None,
        (Some(name), Some(id))
            if !name.is_empty()
                && name.chars().count() <= 32
                && !name.chars().any(char::is_control) =>
        {
            Some((name, id))
        }
        _ => return Err(bad_request()),
    };
    let query = ModerationSubjectQuery {
        search: params.q.unwrap_or_default(),
        after,
        limit: page_size(params.limit)?,
    };
    let page = state
        .communities
        .search_moderation_subjects(
            auth.user.id,
            CommunityId::from_uuid(uuid(&community)?),
            query,
        )
        .await?;
    Ok(Json(serde_json::json!({
        "members": page.members,
        "next_cursor": page.next_cursor.map(|(username, id)| serde_json::json!({"username": username, "id": id})),
    })))
}

#[derive(Deserialize)]
pub struct SummaryParams {
    days: Option<i64>,
    before: Option<String>,
    limit: Option<usize>,
}

pub async fn repeat_offenders(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<String>,
    Query(params): Query<SummaryParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let days = params.days.unwrap_or(30);
    if ![7, 30, 90].contains(&days) {
        return Err(bad_request());
    }
    let page = state
        .communities
        .repeat_offenders(
            auth.user.id,
            CommunityId::from_uuid(uuid(&community)?),
            days,
            cursor(params.before.as_deref())?,
            page_size(params.limit)?,
        )
        .await?;
    Ok(Json(serde_json::json!({
        "members": page.members,
        "minimum_events": REPEAT_EVENT_MINIMUM,
        "next_cursor": page.next_cursor.map(ReportCursor::encode),
    })))
}

pub async fn get_escalation_settings(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<String>,
) -> Result<Json<EscalationSettings>, ApiError> {
    Ok(Json(
        state
            .communities
            .get_escalation_settings(auth.user.id, CommunityId::from_uuid(uuid(&community)?))
            .await?,
    ))
}

pub async fn set_escalation_settings(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<String>,
    ApiJson(settings): ApiJson<EscalationSettings>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .set_escalation_settings(
            auth.user.id,
            CommunityId::from_uuid(uuid(&community)?),
            settings,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn escalation_suggestions(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(community): Path<String>,
) -> Result<Json<EscalationSuggestions>, ApiError> {
    Ok(Json(
        state
            .communities
            .escalation_suggestions(auth.user.id, CommunityId::from_uuid(uuid(&community)?))
            .await?,
    ))
}

pub async fn dismiss_escalation_suggestion(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, member)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let (community, member) = community_and_member(&community, &member)?;
    state
        .communities
        .dismiss_escalation_suggestion(auth.user.id, community, member)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct NoteParams {
    before: Option<String>,
    limit: Option<usize>,
}

pub async fn list_notes(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, member)): Path<(String, String)>,
    Query(params): Query<NoteParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (community, member) = community_and_member(&community, &member)?;
    let page = state
        .communities
        .list_member_notes(
            auth.user.id,
            community,
            member,
            cursor(params.before.as_deref())?,
            page_size(params.limit)?,
        )
        .await?;
    Ok(Json(serde_json::json!({
        "notes": page.notes,
        "next_cursor": page.next_cursor.map(ReportCursor::encode),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddNote {
    body: String,
}

pub async fn add_note(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, member, note)): Path<(String, String, String)>,
    ApiJson(request): ApiJson<AddNote>,
) -> Result<StatusCode, ApiError> {
    let (community, member) = community_and_member(&community, &member)?;
    state
        .communities
        .add_member_note(auth.user.id, community, member, uuid(&note)?, &request.body)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_note(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, member, note)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let (community, member) = community_and_member(&community, &member)?;
    state
        .communities
        .delete_member_note(auth.user.id, community, member, uuid(&note)?)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
