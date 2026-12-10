//! Reactions and pins.

use async_trait::async_trait;
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::{Message, MessageReaction, ReactionEmoji, ReactionMutation},
};
use time::OffsetDateTime;

use crate::error::AppError;

#[async_trait]
pub trait MessageAnnotations: Send + Sync {
    async fn pinned_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<Message>, AppError>;
    async fn set_message_pinned(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        pinned: bool,
    ) -> Result<bool, AppError>;
    async fn list_reactions(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<MessageReaction>, AppError>;
    async fn set_reaction(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        emoji: ReactionEmoji,
        added: bool,
        now: OffsetDateTime,
    ) -> Result<ReactionMutation, AppError>;
}
