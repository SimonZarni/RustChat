//! Bans and timeouts.

use rustchat_domain::identity::{CommunityId, UserId};
use time::Duration;

use crate::error::AppError;

use super::CommunityService;

impl CommunityService {
    pub async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        duration_seconds: i64,
    ) -> Result<(), AppError> {
        if caller == member || !(1..=2_419_200).contains(&duration_seconds) {
            return Err(AppError::InvalidConversationRequest);
        }
        let now = self.clock.now();
        self.repo
            .set_timeout(
                caller,
                community,
                member,
                now,
                now + Duration::seconds(duration_seconds),
            )
            .await
    }

    pub async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        self.repo.clear_timeout(caller, community, member).await
    }

    pub async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        query: crate::ports::TimeoutQuery,
    ) -> Result<crate::ports::TimeoutPage, AppError> {
        self.repo
            .list_timeouts(caller, community, self.clock.now(), query)
            .await
    }

    pub async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        duration_seconds: Option<i64>,
    ) -> Result<(), AppError> {
        if caller == member
            || duration_seconds.is_some_and(|seconds| !(1..=31_536_000).contains(&seconds))
        {
            return Err(AppError::InvalidConversationRequest);
        }
        let now = self.clock.now();
        let expires_at = duration_seconds.map(|seconds| now + Duration::seconds(seconds));
        self.repo
            .ban_member(caller, community, member, now, expires_at)
            .await
    }

    pub async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        query: crate::ports::BanQuery,
    ) -> Result<crate::ports::BanPage, AppError> {
        self.repo
            .list_bans(caller, community, self.clock.now(), query)
            .await
    }

    pub async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        self.repo.unban_member(caller, community, member).await
    }
}
