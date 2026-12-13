//! Moderator blocks on video in voice channels.

use async_trait::async_trait;
use rustchat_domain::identity::{ChannelId, UserId};
use time::OffsetDateTime;

use crate::error::AppError;

#[derive(Debug, Clone)]
pub struct RestrictedMember {
    pub user_id: UserId,
    pub username: String,
}

#[derive(Debug, Clone)]
pub struct VideoRestrictions {
    pub can_moderate: bool,
    /// Empty unless the caller may moderate.
    pub members: Vec<RestrictedMember>,
}

#[async_trait]
pub trait CommunityVoiceModeration: Send + Sync {
    /// Blocks a lower-ranked member's video and records it in the audit log.
    async fn restrict_video(
        &self,
        caller: UserId,
        channel: ChannelId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    /// Lifts a block and records it in the audit log.
    async fn restore_video(
        &self,
        caller: UserId,
        channel: ChannelId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn video_restrictions(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<VideoRestrictions, AppError>;
}
