//! Reports, moderation history and escalation, member notes, the audit log and spam settings.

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

use super::community_id;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateReport {
    target_user_id: Option<Uuid>,
    target_message_id: Option<Uuid>,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveReport {
    resolution: String,
}

#[derive(Serialize)]
pub struct ReportDto {
    id: Uuid,
    reporter_id: Option<Uuid>,
    target_user_id: Option<Uuid>,
    target_message_id: Option<Uuid>,
    target_kind: String,
    target_username: Option<String>,
    channel_name: Option<String>,
    message_content: Option<String>,
    evidence_content: Option<String>,
    reason: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    resolved_at: Option<time::OffsetDateTime>,
    resolved_by: Option<Uuid>,
    resolution: Option<String>,
}

pub async fn create_report(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<CreateReport>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .create_report(
            auth.user.id,
            community_id(&raw)?,
            body.target_user_id.map(UserId::from_uuid),
            body.target_message_id
                .map(rustchat_domain::identity::MessageId::from_uuid),
            &body.reason,
        )
        .await?;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct ReportListParams {
    status: Option<String>,
    kind: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkResolveReports {
    report_ids: Vec<Uuid>,
    resolution: String,
}

pub async fn list_reports(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(params): Query<ReportListParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use rustchat_application::ports::{ReportCursor, ReportKind, ReportQuery, ReportStatus};
    let status = match params.status.as_deref() {
        None | Some("open") => ReportStatus::Open,
        Some("resolved") => ReportStatus::Resolved,
        Some("all") => ReportStatus::All,
        _ => return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST)),
    };
    let kind = match params.kind.as_deref() {
        None | Some("all") => None,
        Some("user") => Some(ReportKind::User),
        Some("message") => Some(ReportKind::Message),
        _ => return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST)),
    };
    let after = params
        .after
        .as_deref()
        .map(|value| {
            ReportCursor::decode(value).ok_or(ApiError::BadRequest(StatusCode::BAD_REQUEST))
        })
        .transpose()?;
    let limit = params.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let page = state
        .communities
        .list_reports(
            auth.user.id,
            community_id(&raw)?,
            ReportQuery {
                status,
                kind,
                after,
                limit,
            },
        )
        .await?;
    let next_cursor = page.next_cursor.map(|cursor| cursor.encode());
    let reports: Vec<ReportDto> = page
        .reports
        .into_iter()
        .map(|r| ReportDto {
            id: r.id,
            reporter_id: r.reporter_id,
            target_user_id: r.target_user_id,
            target_message_id: r.target_message_id,
            target_kind: r.target_kind,
            target_username: r.target_username,
            channel_name: r.channel_name,
            message_content: r.message_content,
            evidence_content: r.evidence_content,
            reason: r.reason,
            created_at: r.created_at,
            resolved_at: r.resolved_at,
            resolved_by: r.resolved_by,
            resolution: r.resolution,
        })
        .collect();
    Ok(Json(
        serde_json::json!({ "reports": reports, "next_cursor": next_cursor }),
    ))
}

pub async fn bulk_resolve_reports(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<BulkResolveReports>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .bulk_resolve_reports(
            auth.user.id,
            community_id(&raw)?,
            &body.report_ids,
            &body.resolution,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn resolve_report(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((raw, report)): Path<(String, String)>,
    ApiJson(body): ApiJson<ResolveReport>,
) -> Result<StatusCode, ApiError> {
    let id = Uuid::parse_str(&report).map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    state
        .communities
        .resolve_report(auth.user.id, community_id(&raw)?, id, &body.resolution)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpamSettingsDto {
    message_limit: i32,
    new_member_limit: i32,
    new_member_hours: i32,
    mention_limit: i32,
    duplicate_limit: i32,
}

pub async fn get_spam_settings(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<SpamSettingsDto>, ApiError> {
    let value = state
        .communities
        .get_spam_settings(auth.user.id, community_id(&raw)?)
        .await?;
    Ok(Json(SpamSettingsDto {
        message_limit: value.message_limit,
        new_member_limit: value.new_member_limit,
        new_member_hours: value.new_member_hours,
        mention_limit: value.mention_limit,
        duplicate_limit: value.duplicate_limit,
    }))
}

pub async fn set_spam_settings(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<SpamSettingsDto>,
) -> Result<StatusCode, ApiError> {
    state
        .communities
        .set_spam_settings(
            auth.user.id,
            community_id(&raw)?,
            rustchat_application::ports::SpamSettings {
                message_limit: body.message_limit,
                new_member_limit: body.new_member_limit,
                new_member_hours: body.new_member_hours,
                mention_limit: body.mention_limit,
                duplicate_limit: body.duplicate_limit,
            },
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn audit_log(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    axum::extract::Query(query): axum::extract::Query<crate::admin::AuditQuery>,
) -> Result<Json<crate::admin::AuditEnvelope>, ApiError> {
    let (before, limit) = query.parse()?;
    let page = state
        .communities
        .list_audit(auth.user.id, community_id(&raw)?, before, limit)
        .await?;
    Ok(Json(page.into()))
}
