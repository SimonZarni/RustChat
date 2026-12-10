//! Threads, following and thread read state.

use async_trait::async_trait;
use rustchat_domain::identity::{ConversationId, MessageId, UserId};

use crate::error::AppError;

use super::{ThreadInboxCursor, ThreadInboxPage, ThreadPage};

#[async_trait]
pub trait MessageThreads: Send + Sync {
    async fn thread_inbox(
        &self,
        caller: UserId,
        before: Option<ThreadInboxCursor>,
        limit: usize,
    ) -> Result<ThreadInboxPage, AppError>;
    async fn thread_notification_recipients(
        &self,
        message: MessageId,
    ) -> Result<Vec<UserId>, AppError>;
    async fn thread_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        before_sequence: Option<i64>,
        limit: usize,
    ) -> Result<ThreadPage, AppError>;
    async fn set_thread_following(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        following: bool,
    ) -> Result<(), AppError>;
    async fn mark_thread_read(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        sequence: i64,
    ) -> Result<i64, AppError>;
    /// Replies the caller has not read in each thread they follow, among the
    /// given roots. Threads the caller does not follow are omitted.
    async fn thread_unread_counts(
        &self,
        caller: UserId,
        conversation: ConversationId,
        roots: &[MessageId],
    ) -> Result<Vec<(MessageId, i64)>, AppError>;
}
