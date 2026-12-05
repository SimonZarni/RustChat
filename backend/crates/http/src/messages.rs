//! Authenticated message sending and history endpoints.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::Message,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendMessage {
    client_message_id: Uuid,
    expected_user_id: Option<Uuid>,
    reply_to_message_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
    #[serde(default)]
    also_in_channel: bool,
    content: String,
    draft_revision: Option<i64>,
    draft_content: Option<String>,
    #[serde(default)]
    attachment_ids: Vec<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateReadCursor {
    sequence: i64,
}

#[derive(Serialize)]
pub struct ReadCursorDto {
    user_id: Uuid,
    sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: time::OffsetDateTime,
}

impl From<rustchat_domain::message::ReadCursor> for ReadCursorDto {
    fn from(cursor: rustchat_domain::message::ReadCursor) -> Self {
        Self {
            user_id: cursor.user_id.as_uuid(),
            sequence: cursor.sequence,
            updated_at: cursor.updated_at,
        }
    }
}

#[derive(Serialize)]
pub struct ReadCursorEnvelope {
    cursor: ReadCursorDto,
}

#[derive(Serialize)]
pub struct ReadCursorsEnvelope {
    cursors: Vec<ReadCursorDto>,
}

#[derive(Serialize)]
pub struct DeliveryCursorDto {
    user_id: Uuid,
    sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: time::OffsetDateTime,
}

impl From<rustchat_domain::message::DeliveryCursor> for DeliveryCursorDto {
    fn from(cursor: rustchat_domain::message::DeliveryCursor) -> Self {
        Self {
            user_id: cursor.user_id.as_uuid(),
            sequence: cursor.sequence,
            updated_at: cursor.updated_at,
        }
    }
}

#[derive(Serialize)]
pub struct DeliveryCursorEnvelope {
    cursor: DeliveryCursorDto,
}

#[derive(Serialize)]
pub struct DeliveryCursorsEnvelope {
    cursors: Vec<DeliveryCursorDto>,
}

#[derive(Serialize)]
pub struct MessageReactionDto {
    message_id: Uuid,
    emoji: String,
    count: i64,
    reacted_by_me: bool,
}

impl From<rustchat_domain::message::MessageReaction> for MessageReactionDto {
    fn from(reaction: rustchat_domain::message::MessageReaction) -> Self {
        Self {
            message_id: reaction.message_id.as_uuid(),
            emoji: reaction.emoji,
            count: reaction.count,
            reacted_by_me: reaction.reacted_by_me,
        }
    }
}

#[derive(Serialize)]
pub struct ReactionsEnvelope {
    reactions: Vec<MessageReactionDto>,
}

#[derive(Serialize)]
pub struct ReactionMutationEnvelope {
    sequence: i64,
    changed: bool,
    reactions: Vec<MessageReactionDto>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetReaction {
    emoji: String,
}

#[derive(Deserialize)]
pub struct ReactionsQuery {
    message_ids: Option<String>,
}

pub async fn advance_read_cursor(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<ReadCursorEnvelope>, ApiError> {
    let conversation = parse_id(&raw)?;
    let cursor = state
        .messages
        .advance_read_cursor(auth.user.id, conversation, body.sequence)
        .await?;
    state.publish_read_cursor(crate::ReadCursorEvent {
        conversation_id: conversation.as_uuid(),
        user_id: cursor.user_id.as_uuid(),
        sequence: cursor.sequence,
        occurred_at: cursor.updated_at,
    });
    Ok(Json(ReadCursorEnvelope {
        cursor: cursor.into(),
    }))
}

/// `POST /conversations/{id}/read-cursor/rewind`: mark messages after `sequence` unread again.
pub async fn rewind_read_cursor(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<ReadCursorEnvelope>, ApiError> {
    let conversation = parse_id(&raw)?;
    let cursor = state
        .messages
        .rewind_read_cursor(auth.user.id, conversation, body.sequence)
        .await?;
    state.publish_read_cursor(crate::ReadCursorEvent {
        conversation_id: conversation.as_uuid(),
        user_id: cursor.user_id.as_uuid(),
        sequence: cursor.sequence,
        occurred_at: cursor.updated_at,
    });
    Ok(Json(ReadCursorEnvelope {
        cursor: cursor.into(),
    }))
}

pub async fn read_cursors(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<ReadCursorsEnvelope>, ApiError> {
    let cursors = state
        .messages
        .read_cursors(auth.user.id, parse_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(ReadCursorsEnvelope { cursors }))
}

pub async fn advance_delivery_cursor(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<UpdateReadCursor>,
) -> Result<Json<DeliveryCursorEnvelope>, ApiError> {
    let conversation = parse_id(&raw)?;
    let cursor = state
        .messages
        .advance_delivery_cursor(auth.user.id, conversation, body.sequence)
        .await?;
    if cursor.advanced {
        state.publish_delivery_cursor(crate::DeliveryCursorEvent {
            conversation_id: conversation.as_uuid(),
            user_id: cursor.user_id.as_uuid(),
            sequence: cursor.sequence,
            occurred_at: cursor.updated_at,
        });
    }
    Ok(Json(DeliveryCursorEnvelope {
        cursor: cursor.into(),
    }))
}

pub async fn delivery_cursors(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<DeliveryCursorsEnvelope>, ApiError> {
    let cursors = state
        .messages
        .delivery_cursors(auth.user.id, parse_id(&raw)?)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(DeliveryCursorsEnvelope { cursors }))
}

pub async fn list_reactions(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(query): Query<ReactionsQuery>,
) -> Result<Json<ReactionsEnvelope>, ApiError> {
    let messages = query
        .message_ids
        .unwrap_or_default()
        .split(',')
        .filter(|value| !value.is_empty())
        .map(parse_message_id)
        .collect::<Result<Vec<_>, _>>()?;
    if messages.len() > 100 {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let reactions = state
        .messages
        .list_reactions(auth.user.id, parse_id(&raw)?, &messages)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(ReactionsEnvelope { reactions }))
}

pub async fn add_reaction(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
    ApiJson(body): ApiJson<SetReaction>,
) -> Result<Json<ReactionMutationEnvelope>, ApiError> {
    set_reaction(state, auth.user.id, conversation, message, body.emoji, true).await
}

pub async fn remove_reaction(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
    ApiJson(body): ApiJson<SetReaction>,
) -> Result<Json<ReactionMutationEnvelope>, ApiError> {
    set_reaction(
        state,
        auth.user.id,
        conversation,
        message,
        body.emoji,
        false,
    )
    .await
}

async fn set_reaction(
    state: AppState,
    user_id: rustchat_domain::identity::UserId,
    raw_conversation: String,
    raw_message: String,
    emoji: String,
    added: bool,
) -> Result<Json<ReactionMutationEnvelope>, ApiError> {
    let conversation = parse_id(&raw_conversation)?;
    let message_id = parse_message_id(&raw_message)?;
    let mutation = state
        .messages
        .set_reaction(user_id, conversation, message_id, emoji.clone(), added)
        .await?;
    if mutation.changed {
        state.publish_reaction(crate::ReactionEvent {
            conversation_id: conversation.as_uuid(),
            message_id: message_id.as_uuid(),
            user_id: user_id.as_uuid(),
            sequence: mutation.sequence,
            emoji,
            added,
            occurred_at: time::OffsetDateTime::now_utc(),
        });
    }
    Ok(Json(ReactionMutationEnvelope {
        sequence: mutation.sequence,
        changed: mutation.changed,
        reactions: mutation.reactions.into_iter().map(Into::into).collect(),
    }))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    before_sequence: Option<i64>,
    after_sequence: Option<i64>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub struct MessageDto {
    id: Uuid,
    conversation_id: Uuid,
    /// `null` when a webhook posted the message; see `webhook_name`.
    sender_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    webhook_name: Option<String>,
    sequence: i64,
    client_message_id: Uuid,
    reply_to_message_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
    also_in_channel: bool,
    reply_count: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    last_reply_at: Option<time::OffsetDateTime>,
    mentioned_user_ids: Vec<Uuid>,
    content: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    edited_at: Option<time::OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    deleted_at: Option<time::OffsetDateTime>,
    attachments: Vec<crate::attachments::AttachmentDto>,
}

impl From<Message> for MessageDto {
    fn from(message: Message) -> Self {
        Self {
            id: message.id.as_uuid(),
            conversation_id: message.conversation_id.as_uuid(),
            sender_id: message.sender_id.map(|id| id.as_uuid()),
            webhook_name: message.webhook_name,
            sequence: message.sequence,
            client_message_id: message.client_message_id,
            reply_to_message_id: message.reply_to_message_id.map(|id| id.as_uuid()),
            thread_root_id: message.thread_root_id.map(|id| id.as_uuid()),
            also_in_channel: message.also_in_channel,
            reply_count: message.thread_reply_count,
            last_reply_at: message.thread_last_reply_at,
            mentioned_user_ids: message
                .mentioned_user_ids
                .into_iter()
                .map(|id| id.as_uuid())
                .collect(),
            content: message.content.as_str().to_owned(),
            created_at: message.created_at,
            edited_at: message.edited_at,
            deleted_at: message.deleted_at,
            attachments: Vec::new(),
        }
    }
}

#[derive(Serialize)]
pub struct MessageEnvelope {
    message: MessageDto,
}

#[derive(Serialize)]
pub struct PinnedMessagesEnvelope {
    messages: Vec<MessageDto>,
}

#[derive(Deserialize)]
pub struct DraftQuery {
    user_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveDraft {
    user_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
    content: String,
    reply_to_message_id: Option<Uuid>,
    revision: i64,
    operation_id: Uuid,
}

#[derive(Serialize)]
pub struct DraftDto {
    content: String,
    revision: i64,
    reply_to_message_id: Option<Uuid>,
    reply_to_preview: Option<String>,
    operation_id: Option<Uuid>,
}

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

pub async fn get_draft(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(query): Query<DraftQuery>,
) -> Result<Json<DraftDto>, ApiError> {
    if query.user_id.is_some_and(|id| id != auth.user.id.as_uuid()) {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let draft = state
        .messages
        .get_draft(
            auth.user.id,
            parse_id(&raw)?,
            query.thread_root_id.map(MessageId::from_uuid),
        )
        .await?;
    Ok(Json(draft.map_or(
        DraftDto {
            content: String::new(),
            revision: 0,
            reply_to_message_id: None,
            reply_to_preview: None,
            operation_id: None,
        },
        |d| DraftDto {
            content: d.content,
            revision: d.revision,
            reply_to_message_id: d.reply_to_message_id.map(|id| id.as_uuid()),
            reply_to_preview: d.reply_to_preview,
            operation_id: Some(d.operation_id),
        },
    )))
}

pub async fn save_draft(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<SaveDraft>,
) -> Result<Json<DraftDto>, ApiError> {
    if body.user_id.is_some_and(|id| id != auth.user.id.as_uuid()) {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let draft = state
        .messages
        .save_draft(
            auth.user.id,
            parse_id(&raw)?,
            body.thread_root_id.map(MessageId::from_uuid),
            body.content,
            body.reply_to_message_id.map(MessageId::from_uuid),
            body.revision,
            body.operation_id,
        )
        .await?;
    Ok(Json(DraftDto {
        content: draft.content,
        revision: draft.revision,
        reply_to_message_id: draft.reply_to_message_id.map(|id| id.as_uuid()),
        reply_to_preview: draft.reply_to_preview,
        operation_id: Some(draft.operation_id),
    }))
}

pub async fn pinned_messages(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<PinnedMessagesEnvelope>, ApiError> {
    let messages = state
        .messages
        .pinned_messages(auth.user.id, parse_id(&raw)?)
        .await?;
    Ok(Json(PinnedMessagesEnvelope {
        messages: messages.into_iter().map(Into::into).collect(),
    }))
}

pub async fn pin(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let conversation = parse_id(&conversation)?;
    let changed = state
        .messages
        .set_message_pinned(
            auth.user.id,
            conversation,
            parse_message_id(&message)?,
            true,
        )
        .await?;
    if changed {
        state.publish_pins(crate::PinEvent {
            conversation_id: conversation.as_uuid(),
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn unpin(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let conversation = parse_id(&conversation)?;
    let changed = state
        .messages
        .set_message_pinned(
            auth.user.id,
            conversation,
            parse_message_id(&message)?,
            false,
        )
        .await?;
    if changed {
        state.publish_pins(crate::PinEvent {
            conversation_id: conversation.as_uuid(),
        });
    }
    Ok(StatusCode::NO_CONTENT)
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

pub async fn send(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<SendMessage>,
) -> Result<(StatusCode, Json<MessageEnvelope>), ApiError> {
    if body
        .expected_user_id
        .is_some_and(|id| id != auth.user.id.as_uuid())
    {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let conversation_id = parse_id(&raw)?;
    let attachments = body
        .attachment_ids
        .into_iter()
        .map(rustchat_domain::identity::AttachmentId::from_uuid)
        .collect::<Vec<_>>();
    if body.also_in_channel && body.thread_root_id.is_none() {
        return Err(ApiError::BadRequest(StatusCode::UNPROCESSABLE_ENTITY));
    }
    let draft_clear = match (body.draft_revision, body.draft_content) {
        (None, None) => None,
        (Some(revision), Some(content))
            if revision > 0
                && content.len() <= 16000
                && content.chars().count() <= 4000
                && !content.contains('\0') =>
        {
            Some(rustchat_application::ports::DraftClear { revision, content })
        }
        _ => return Err(rustchat_application::error::AppError::InvalidDraft.into()),
    };
    let content = rustchat_domain::message::MessageContent::parse_with_attachments(
        body.content,
        !attachments.is_empty(),
    )
    .map_err(rustchat_application::error::AppError::from)?;
    let message = state
        .messages
        .send_thread_message(rustchat_application::ports::ThreadMessageRequest {
            caller: auth.user.id,
            conversation: conversation_id,
            client_message_id: MessageId::from_uuid(body.client_message_id),
            reply_to_message_id: body.reply_to_message_id.map(MessageId::from_uuid),
            thread_root_id: body.thread_root_id.map(MessageId::from_uuid),
            also_in_channel: body.also_in_channel,
            content,
            attachments,
            draft_clear,
        })
        .await?;
    if let Ok(conversation) = state.conversations.get(auth.user.id, conversation_id).await
        && matches!(
            conversation.kind,
            rustchat_domain::conversation::ConversationKind::Direct
        )
        && let Some(recipient) = conversation
            .members
            .iter()
            .find(|member| **member != auth.user.id)
    {
        state.publish_notification(crate::NotificationEvent {
            event_id: message.id.as_uuid(),
            recipient_id: recipient.as_uuid(),
            kind: "direct_message".to_owned(),
            occurred_at: message.created_at,
        });
    }
    publish_list_change(&state, auth.user.id, &message, true).await;
    if message.thread_root_id.is_some() {
        for recipient in state
            .messages
            .thread_notification_recipients(message.id)
            .await?
        {
            state.publish_notification(crate::NotificationEvent {
                event_id: message.id.as_uuid(),
                recipient_id: recipient.as_uuid(),
                kind: "thread_reply".to_owned(),
                occurred_at: message.created_at,
            });
        }
    }
    for recipient in &message.mentioned_user_ids {
        if message.thread_root_id.is_some() {
            break;
        }
        if *recipient != auth.user.id
            && state
                .conversations
                .share_conversation(auth.user.id, *recipient)
                .await
                .unwrap_or(false)
        {
            state.publish_notification(crate::NotificationEvent {
                event_id: message.id.as_uuid(),
                recipient_id: recipient.as_uuid(),
                kind: "mention".to_owned(),
                occurred_at: message.created_at,
            });
        }
    }
    let mut message_dto = MessageDto::from(message.clone());
    if let Some(attachments) = &state.attachments {
        message_dto.attachments = attachments
            .list_for_messages(auth.user.id, conversation_id, &[message.id])
            .await?
            .into_iter()
            .map(Into::into)
            .collect();
    }
    Ok((
        StatusCode::CREATED,
        Json(MessageEnvelope {
            message: message_dto,
        }),
    ))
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
#[serde(deny_unknown_fields)]
pub struct EditMessage {
    content: String,
}

async fn publish_list_change(
    state: &AppState,
    actor: UserId,
    message: &rustchat_domain::message::Message,
    group_only: bool,
) {
    if message.thread_root_id.is_some() && !message.also_in_channel {
        return;
    }
    if let Ok(recipients) = state
        .conversations
        .private_activity_members(actor, message.conversation_id, group_only)
        .await
    {
        for recipient in recipients {
            state.publish_conversation_activity(crate::NotificationEvent {
                event_id: Uuid::now_v7(),
                recipient_id: recipient.as_uuid(),
                kind: "conversation_activity".to_owned(),
                occurred_at: time::OffsetDateTime::now_utc(),
            });
        }
    }
}

pub async fn edit(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
    ApiJson(body): ApiJson<EditMessage>,
) -> Result<Json<MessageEnvelope>, ApiError> {
    let updated = state
        .messages
        .edit(
            auth.user.id,
            parse_id(&conversation)?,
            parse_message_id(&message)?,
            body.content,
        )
        .await?;
    state.publish_message(&updated);
    state.publish_pins(crate::PinEvent {
        conversation_id: updated.conversation_id.as_uuid(),
    });
    publish_list_change(&state, auth.user.id, &updated, false).await;
    Ok(Json(MessageEnvelope {
        message: updated.into(),
    }))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
) -> Result<Json<MessageEnvelope>, ApiError> {
    let deleted = state
        .messages
        .delete(
            auth.user.id,
            parse_id(&conversation)?,
            parse_message_id(&message)?,
        )
        .await?;
    state.publish_message(&deleted);
    state.publish_pins(crate::PinEvent {
        conversation_id: deleted.conversation_id.as_uuid(),
    });
    publish_list_change(&state, auth.user.id, &deleted, false).await;
    Ok(Json(MessageEnvelope {
        message: deleted.into(),
    }))
}

fn parse_message_id(raw: &str) -> Result<MessageId, ApiError> {
    Uuid::parse_str(raw)
        .map(MessageId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))
}

pub(crate) fn parse_id(raw: &str) -> Result<ConversationId, ApiError> {
    Uuid::parse_str(raw)
        .map(ConversationId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))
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
