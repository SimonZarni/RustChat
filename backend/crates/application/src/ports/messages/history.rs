//! Reading history, search and shared files.

use async_trait::async_trait;
use rustchat_domain::{
    identity::{ConversationId, UserId},
    message::MessagePage,
};

use crate::error::AppError;

use super::{MessageSearchPage, MessageSearchQuery, SharedFilesPage};

#[async_trait]
pub trait MessageHistory: Send + Sync {
    async fn shared_files(
        &self,
        caller: UserId,
        conversation: ConversationId,
        category: &str,
        before: Option<(i64, uuid::Uuid)>,
        limit: usize,
    ) -> Result<SharedFilesPage, AppError>;
    /// Messages the caller may read that contain the query text, newest first.
    async fn search(
        &self,
        caller: UserId,
        query: MessageSearchQuery,
    ) -> Result<MessageSearchPage, AppError>;
    async fn list_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        before_sequence: Option<i64>,
        after_sequence: Option<i64>,
        limit: usize,
    ) -> Result<MessagePage, AppError>;
}
