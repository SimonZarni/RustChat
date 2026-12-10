//! Thread inbox, thread reading and following.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{HistoryQuery, MessageDto, UpdateReadCursor, parse_id, parse_message_id};
#[derive(Deserialize)]
pub struct ThreadInboxQuery {
    before: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub struct ThreadInboxItemDto {
    root_id: Uuid,
    conversation_id: Uuid,
    community_id: Option<Uuid>,
    conversation_name: String,
    preview: String,
    #[serde(with = "time::serde::rfc3339")]
    activity_at: time::OffsetDateTime,
    unread_count: i64,
}

#[derive(Serialize)]
pub struct ThreadInboxEnvelope {
    threads: Vec<ThreadInboxItemDto>,
    next_cursor: Option<String>,
}

pub async fn thread_inbox(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Query(query): Query<ThreadInboxQuery>,
) -> Result<Json<ThreadInboxEnvelope>, ApiError> {
    let before = query
        .before
        .as_deref()
        .map(|raw| {
            rustchat_application::ports::ThreadInboxCursor::decode(raw)
                .ok_or(ApiError::BadRequest(StatusCode::BAD_REQUEST))
        })
        .transpose()?;
    let limit = query.limit.unwrap_or(20);
    if !(1..=50).contains(&limit) {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let page = state
        .messages
        .thread_inbox(auth.user.id, before, limit)
        .await?;
    Ok(Json(ThreadInboxEnvelope {
        next_cursor: page.next_cursor.map(|cursor| cursor.encode()),
        threads: page
            .items
            .into_iter()
            .map(|item| ThreadInboxItemDto {
                root_id: item.root.as_uuid(),
                conversation_id: item.conversation.as_uuid(),
                community_id: item.community_id,
                conversation_name: item.conversation_name,
                preview: item.preview,
                activity_at: item.activity,
                unread_count: item.unread_count,
            })
            .collect(),
    }))
}

#[derive(Serialize)]
pub struct ThreadEnvelope {
    following: bool,
    root: MessageDto,
    replies: Vec<MessageDto>,
    next_before: Option<i64>,
    read_sequence: Option<i64>,
    /// Replies by others the caller has not read; 0 when they do not follow.
    unread_count: i64,
}

pub async fn thread(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, root)): Path<(String, String)>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<ThreadEnvelope>, ApiError> {
    if query.after_sequence.is_some() || query.before_sequence.is_some_and(|value| value <= 0) {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let conversation = parse_id(&conversation)?;
    let page = state
        .messages
        .thread_for_member(
            auth.user.id,
            conversation,
            parse_message_id(&root)?,
            query.before_sequence,
            query.limit.unwrap_or(50),
        )
        .await?;
    let mut ids = vec![page.root.id];
    ids.extend(page.replies.messages.iter().map(|message| message.id));
    let attachments = if let Some(service) = &state.attachments {
        service
            .list_for_messages(auth.user.id, conversation, &ids)
            .await?
    } else {
        Vec::new()
    };
    let mut by_message =
        std::collections::HashMap::<Uuid, Vec<crate::attachments::AttachmentDto>>::new();
    for item in attachments {
        if let Some(id) = item.message_id {
            by_message
                .entry(id.as_uuid())
                .or_default()
                .push(item.into());
        }
    }
    let unread_count = state
        .messages
        .thread_unread_counts(auth.user.id, conversation, &[page.root.id])
        .await?
        .first()
        .map_or(0, |(_, unread)| *unread);
    let root_id = page.root.id.as_uuid();
    let mut root = MessageDto::from(page.root);
    root.attachments = by_message.remove(&root_id).unwrap_or_default();
    let replies = page
        .replies
        .messages
        .into_iter()
        .map(|message| {
            let id = message.id.as_uuid();
            let mut dto = MessageDto::from(message);
            dto.attachments = by_message.remove(&id).unwrap_or_default();
            dto
        })
        .collect();
    Ok(Json(ThreadEnvelope {
        following: page.following,
        root,
        replies,
        next_before: page.replies.next_before,
        read_sequence: page.read_sequence,
        unread_count,
    }))
}

#[derive(Deserialize)]
pub struct ThreadFollowRequest {
    following: bool,
}

pub async fn follow_thread(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, root)): Path<(String, String)>,
    ApiJson(body): ApiJson<ThreadFollowRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .messages
        .set_thread_following(
            auth.user.id,
            parse_id(&conversation)?,
            parse_message_id(&root)?,
            body.following,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct ThreadReadEnvelope {
    sequence: i64,
}

pub async fn read_thread(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, root)): Path<(String, String)>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<ThreadReadEnvelope>, ApiError> {
    let sequence = state
        .messages
        .mark_thread_read(
            auth.user.id,
            parse_id(&conversation)?,
            parse_message_id(&root)?,
            body.sequence,
        )
        .await?;
    Ok(Json(ThreadReadEnvelope { sequence }))
}
