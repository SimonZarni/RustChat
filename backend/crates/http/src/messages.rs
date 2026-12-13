//! Authenticated message sending and history endpoints.

mod annotations;
mod cursors;
mod drafts;
mod forum;
mod history;
mod threads;
mod writing;

pub use annotations::*;
pub use cursors::*;
pub use drafts::*;
pub use forum::*;
pub use history::*;
pub use threads::*;
pub use writing::*;

use axum::http::StatusCode;
use rustchat_domain::{
    identity::{ConversationId, MessageId},
    message::Message,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ApiError;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateReadCursor {
    sequence: i64,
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
