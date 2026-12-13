//! Posts in forum channels.

use async_trait::async_trait;
use rustchat_domain::{
    identity::{ChannelId, ConversationId, MessageId, UserId},
    message::Message,
};
use time::OffsetDateTime;

use crate::error::AppError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ForumOrder {
    /// Most recently posted or replied to first.
    #[default]
    Activity,
    Newest,
}

/// Keyset position in a post list: the sort time and the post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForumCursor {
    pub at: OffsetDateTime,
    pub post: MessageId,
}

impl ForumCursor {
    /// `<unix microseconds>_<message id>`.
    pub fn encode(self) -> String {
        format!(
            "{}_{}",
            self.at.unix_timestamp_nanos() / 1_000,
            self.post.as_uuid()
        )
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let micros: i128 = micros.parse().ok()?;
        Some(Self {
            at: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?).ok()?,
            post: MessageId::from_uuid(uuid::Uuid::parse_str(id).ok()?),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ForumPost {
    pub message: Message,
    pub title: String,
    pub closed: bool,
    /// Whether the caller may close it, or reopen it when closed.
    pub can_close: bool,
    pub last_activity: OffsetDateTime,
}

#[derive(Debug)]
pub struct ForumPage {
    pub posts: Vec<ForumPost>,
    pub next_cursor: Option<ForumCursor>,
}

#[async_trait]
pub trait MessageForum: Send + Sync {
    /// The conversation behind a forum channel the caller can read.
    async fn forum_conversation(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<ConversationId, AppError>;
    async fn forum_posts(
        &self,
        caller: UserId,
        channel: ChannelId,
        order: ForumOrder,
        before: Option<ForumCursor>,
        limit: usize,
    ) -> Result<ForumPage, AppError>;
    async fn forum_post(
        &self,
        caller: UserId,
        channel: ChannelId,
        post: MessageId,
    ) -> Result<ForumPost, AppError>;
    async fn set_post_closed(
        &self,
        caller: UserId,
        channel: ChannelId,
        post: MessageId,
        closed: bool,
    ) -> Result<(), AppError>;
}
