//! Read and delivery cursors.

use async_trait::async_trait;
use rustchat_domain::{
    identity::{ConversationId, UserId},
    message::{DeliveryCursor, ReadCursor},
};
use time::OffsetDateTime;

use crate::error::AppError;

#[async_trait]
pub trait MessageCursors: Send + Sync {
    async fn advance_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError>;
    /// Moves the caller's read position back to `sequence` ("mark as unread"). It
    /// never moves the position forward; a value at or above the current one
    /// leaves it unchanged.
    async fn rewind_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError>;
    async fn read_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<ReadCursor>, AppError>;
    async fn advance_delivery_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<DeliveryCursor, AppError>;
    async fn delivery_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<DeliveryCursor>, AppError>;
}
