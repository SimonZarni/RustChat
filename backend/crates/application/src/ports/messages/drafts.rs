//! Synchronized drafts.

use async_trait::async_trait;
use rustchat_domain::identity::{ConversationId, MessageId, UserId};

use crate::error::AppError;

use super::MessageDraft;

#[async_trait]
pub trait MessageDrafts: Send + Sync {
    async fn get_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
    ) -> Result<Option<MessageDraft>, AppError>;
    #[allow(clippy::too_many_arguments)] // One revision-checked write, including its quote target.
    async fn save_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
        content: String,
        reply_to_message_id: Option<MessageId>,
        revision: i64,
        operation: uuid::Uuid,
    ) -> Result<MessageDraft, AppError>;
}
