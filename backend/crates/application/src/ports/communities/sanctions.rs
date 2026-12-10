//! Bans and timeouts.

use async_trait::async_trait;
use rustchat_domain::identity::{CommunityId, UserId};
use time::OffsetDateTime;

use crate::error::AppError;

use crate::ports::{BanPage, BanQuery, TimeoutPage, TimeoutQuery};

#[async_trait]
pub trait CommunitySanctions: Send + Sync {
    async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: TimeoutQuery,
    ) -> Result<TimeoutPage, AppError>;
    async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<(), AppError>;
    async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: BanQuery,
    ) -> Result<BanPage, AppError>;
    async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
}
