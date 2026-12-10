//! Conversation history, search and shared files.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_domain::identity::{ConversationId, MessageId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ApiError, AppState, auth::AuthUser};

use super::{HistoryQuery, MessageDto, parse_id};
#[derive(Deserialize)]
pub struct SharedFilesQuery {
    category: Option<String>,
    before_sequence: Option<i64>,
    before_id: Option<Uuid>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub struct SharedFileDto {
    #[serde(flatten)]
    attachment: crate::attachments::AttachmentDto,
    message_sequence: i64,
    thread_root_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct SharedFilesEnvelope {
    files: Vec<SharedFileDto>,
    next_before_sequence: Option<i64>,
    next_before_id: Option<Uuid>,
    used_bytes: i64,
    quota_bytes: Option<i64>,
}

pub async fn shared_files(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(query): Query<SharedFilesQuery>,
) -> Result<Json<SharedFilesEnvelope>, ApiError> {
    let category = query.category.as_deref().unwrap_or("all");
    if !matches!(category, "all" | "image" | "pdf" | "text") {
        return Err(ApiError::BadRequest(StatusCode::UNPROCESSABLE_ENTITY));
    }
    let before = match (query.before_sequence, query.before_id) {
        (None, None) => None,
        (Some(sequence), Some(id)) if sequence > 0 => Some((sequence, id)),
        _ => return Err(ApiError::BadRequest(StatusCode::UNPROCESSABLE_ENTITY)),
    };
    let page = state
        .messages
        .shared_files(
            auth.user.id,
            parse_id(&raw)?,
            category,
            before,
            query.limit.unwrap_or(50),
        )
        .await?;
    Ok(Json(SharedFilesEnvelope {
        files: page
            .files
            .into_iter()
            .map(|file| SharedFileDto {
                attachment: file.attachment.into(),
                message_sequence: file.message_sequence,
                thread_root_id: file.thread_root_id.map(|id| id.as_uuid()),
            })
            .collect(),
        next_before_sequence: page.next_before.map(|cursor| cursor.0),
        next_before_id: page.next_before.map(|cursor| cursor.1),
        used_bytes: page.used_bytes,
        quota_bytes: state
            .attachments
            .as_ref()
            .map(|service| service.quota_bytes()),
    }))
}

#[derive(Serialize)]
pub struct MessagesEnvelope {
    messages: Vec<MessageDto>,
    next_before: Option<i64>,
    next_after: Option<i64>,
    /// Unread replies per followed thread, keyed by root message id; roots
    /// with nothing unread are omitted.
    thread_unread: std::collections::HashMap<Uuid, i64>,
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<MessagesEnvelope>, ApiError> {
    if query.before_sequence.is_some_and(|sequence| sequence <= 0)
        || query.after_sequence.is_some_and(|sequence| sequence < 0)
        || (query.before_sequence.is_some() && query.after_sequence.is_some())
    {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let page = state
        .messages
        .list(
            auth.user.id,
            parse_id(&raw)?,
            query.before_sequence,
            query.after_sequence,
            query.limit.unwrap_or(50),
        )
        .await?;
    let message_ids = page
        .messages
        .iter()
        .map(|message| message.id)
        .collect::<Vec<_>>();
    let attachments = if let Some(service) = &state.attachments {
        service
            .list_for_messages(auth.user.id, parse_id(&raw)?, &message_ids)
            .await?
    } else {
        Vec::new()
    };
    let mut by_message =
        std::collections::HashMap::<Uuid, Vec<crate::attachments::AttachmentDto>>::new();
    for attachment in attachments {
        if let Some(message_id) = attachment.message_id {
            by_message
                .entry(message_id.as_uuid())
                .or_default()
                .push(attachment.into());
        }
    }
    let roots = page
        .messages
        .iter()
        .filter(|message| message.thread_reply_count > 0)
        .map(|message| message.id)
        .collect::<Vec<_>>();
    let thread_unread = state
        .messages
        .thread_unread_counts(auth.user.id, parse_id(&raw)?, &roots)
        .await?
        .into_iter()
        .map(|(root, unread)| (root.as_uuid(), unread))
        .collect();
    let messages = page
        .messages
        .into_iter()
        .map(|message| {
            let id = message.id.as_uuid();
            let mut dto = MessageDto::from(message);
            dto.attachments = by_message.remove(&id).unwrap_or_default();
            dto
        })
        .collect();
    Ok(Json(MessagesEnvelope {
        messages,
        next_before: page.next_before,
        next_after: page.next_after,
        thread_unread,
    }))
}

#[derive(Deserialize)]
pub struct SearchParams {
    q: Option<String>,
    conversation_id: Option<Uuid>,
    thread: Option<String>,
    thread_root_id: Option<Uuid>,
    from: Option<String>,
    since: Option<String>,
    until: Option<String>,
    before: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub struct SearchChannelDto {
    id: Uuid,
    name: String,
    community_id: Uuid,
    community_name: String,
}

#[derive(Serialize)]
pub struct SearchHitDto {
    message_id: Uuid,
    conversation_id: Uuid,
    conversation_kind: &'static str,
    conversation_name: Option<String>,
    channel: Option<SearchChannelDto>,
    sequence: i64,
    thread_root_id: Option<Uuid>,
    sender_id: Option<Uuid>,
    sender_username: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    edited_at: Option<time::OffsetDateTime>,
    snippet: String,
}

#[derive(Serialize)]
pub struct SearchEnvelope {
    results: Vec<SearchHitDto>,
    next_cursor: Option<String>,
}

fn parse_instant(raw: Option<String>) -> Result<Option<time::OffsetDateTime>, ApiError> {
    raw.map(|value| {
        time::OffsetDateTime::parse(&value, &time::format_description::well_known::Rfc3339)
            .map_err(|_| rustchat_application::error::AppError::InvalidSearch.into())
    })
    .transpose()
}

/// `GET /api/v1/search/messages`: messages the caller may read that contain the text.
pub async fn search(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Query(params): Query<SearchParams>,
) -> Result<Json<SearchEnvelope>, ApiError> {
    use rustchat_application::{
        error::AppError,
        ports::{MessageSearchCursor, MessageSearchQuery},
    };
    let before = params
        .before
        .as_deref()
        .map(|raw| MessageSearchCursor::decode(raw).ok_or(AppError::InvalidSearch))
        .transpose()?;
    let query = MessageSearchQuery {
        text: params.q.unwrap_or_default(),
        conversation: params.conversation_id.map(ConversationId::from_uuid),
        thread_filter: match params.thread.as_deref() {
            None | Some("all") => None,
            Some("only") => Some(true),
            Some("exclude") => Some(false),
            Some(_) => return Err(AppError::InvalidSearch.into()),
        },
        thread_root: params.thread_root_id.map(MessageId::from_uuid),
        sender_username: params.from,
        since: parse_instant(params.since)?,
        until: parse_instant(params.until)?,
        before,
        // An explicit limit outside 1..=50 is a client error, not silently clamped.
        limit: match params.limit {
            None => 20,
            Some(limit) if (1..=50).contains(&limit) => limit,
            Some(_) => return Err(AppError::InvalidSearch.into()),
        },
    };
    if query.thread_root.is_some() && query.thread_filter == Some(false) {
        return Err(AppError::InvalidSearch.into());
    }
    let page = state.messages.search(auth.user.id, query).await?;
    Ok(Json(SearchEnvelope {
        results: page
            .hits
            .into_iter()
            .map(|hit| SearchHitDto {
                message_id: hit.message_id.as_uuid(),
                conversation_id: hit.conversation_id.as_uuid(),
                conversation_kind: match hit.conversation_kind {
                    rustchat_domain::conversation::ConversationKind::Direct => "direct",
                    rustchat_domain::conversation::ConversationKind::Group => "group",
                },
                conversation_name: hit.conversation_name,
                channel: hit.channel.map(|channel| SearchChannelDto {
                    id: channel.channel_id,
                    name: channel.channel_name,
                    community_id: channel.community_id,
                    community_name: channel.community_name,
                }),
                sequence: hit.sequence,
                thread_root_id: hit.thread_root_id.map(|id| id.as_uuid()),
                sender_id: hit.sender_id.map(|id| id.as_uuid()),
                sender_username: hit.sender_username,
                created_at: hit.created_at,
                edited_at: hit.edited_at,
                snippet: hit.snippet,
            })
            .collect(),
        next_cursor: page.next_cursor.map(|cursor| cursor.encode()),
    }))
}
