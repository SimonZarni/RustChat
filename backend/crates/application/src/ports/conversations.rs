//! Conversation lists and summaries.

use async_trait::async_trait;
use rustchat_domain::{
    conversation::{Conversation, ConversationName},
    identity::{ConversationId, User, UserId},
};
use time::OffsetDateTime;

use crate::error::AppError;

/// Keyset position in the conversation list, ordered by most recent activity.
/// It carries the sort key itself, so a conversation that moves while a client
/// pages cannot shift the boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversationCursor {
    pub activity_at: OffsetDateTime,
    pub id: ConversationId,
}

impl ConversationCursor {
    /// `<activity unix microseconds>_<conversation id>`.
    pub fn encode(&self) -> String {
        format!(
            "{}_{}",
            self.activity_at.unix_timestamp_nanos() / 1_000,
            self.id.as_uuid()
        )
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let micros: i128 = micros.parse().ok()?;
        Some(Self {
            activity_at: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?)
                .ok()?,
            id: ConversationId::from_uuid(uuid::Uuid::parse_str(id).ok()?),
        })
    }
}

/// Newest message the viewer may see in a conversation. Deleted messages and
/// messages from senders the viewer has a block relationship with are skipped.
#[derive(Debug, Clone)]
pub struct LastMessagePreview {
    pub sender_id: UserId,
    pub sender_username: String,
    pub sequence: i64,
    pub created_at: OffsetDateTime,
    /// Whitespace-collapsed and truncated; `None` for attachment-only messages.
    pub text: Option<String>,
    pub has_attachments: bool,
}

#[derive(Debug, Clone)]
pub struct ConversationSummary {
    pub conversation: Conversation,
    /// Time of the newest message, or the creation time while it is empty.
    pub last_activity_at: OffsetDateTime,
    pub last_message: Option<LastMessagePreview>,
    /// Messages from other members after the viewer's read cursor, excluding
    /// deleted messages and blocked senders. Capped at [`MAX_UNREAD_COUNT`].
    pub unread_count: i64,
}

pub const MAX_UNREAD_COUNT: i64 = 100;

#[derive(Debug, Clone)]
pub struct ConversationSummaryPage {
    pub items: Vec<ConversationSummary>,
    pub next_cursor: Option<ConversationCursor>,
}

#[async_trait]
pub trait ConversationRepository: Send + Sync {
    async fn private_activity_members(
        &self,
        caller: UserId,
        conversation: ConversationId,
        group_only: bool,
    ) -> Result<Vec<UserId>, AppError>;
    async fn create_or_get_direct(
        &self,
        caller: UserId,
        target: UserId,
    ) -> Result<Conversation, AppError>;
    async fn create_group(
        &self,
        creator: UserId,
        name: Option<ConversationName>,
        members: Vec<UserId>,
        max_members: usize,
    ) -> Result<Conversation, AppError>;
    async fn add_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
        max_members: usize,
    ) -> Result<(), AppError>;
    async fn remove_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn list_for_member(
        &self,
        caller: UserId,
        before: Option<ConversationCursor>,
        limit: usize,
    ) -> Result<ConversationSummaryPage, AppError>;
    async fn find_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Conversation, AppError>;
    async fn members_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<User>, AppError>;
    async fn members_presence_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<(User, bool)>, AppError>;
    async fn share_conversation(&self, first: UserId, second: UserId) -> Result<bool, AppError>;
}
