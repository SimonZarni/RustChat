//! Sending, editing and deleting messages.

use async_trait::async_trait;
use rustchat_domain::{
    identity::{AttachmentId, ConversationId, MessageId, UserId},
    message::{Message, MessageContent},
};

use crate::error::AppError;

use super::ThreadMessageRequest;

#[async_trait]
pub trait MessageWriting: Send + Sync {
    async fn send_thread_message(&self, request: ThreadMessageRequest)
    -> Result<Message, AppError>;
    async fn send(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
    ) -> Result<Message, AppError>;
    async fn send_with_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
        attachments: Vec<AttachmentId>,
    ) -> Result<Message, AppError> {
        if !attachments.is_empty() {
            return Err(AppError::InvalidAttachmentRequest);
        }
        self.send(
            caller,
            conversation,
            client_message_id,
            reply_to_message_id,
            content,
        )
        .await
    }
    async fn edit(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        content: MessageContent,
    ) -> Result<Message, AppError>;
    async fn delete(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
    ) -> Result<Message, AppError>;
}
