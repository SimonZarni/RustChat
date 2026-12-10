//! Members, invites, joining and join controls.

use rustchat_domain::{
    community::Community,
    identity::{CommunityId, User, UserId},
};
use time::Duration;

use crate::error::AppError;

use super::CommunityService;

impl CommunityService {
    pub async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<crate::ports::JoinControls, AppError> {
        self.repo.get_join_controls(caller, community).await
    }

    pub async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: crate::ports::JoinControls,
    ) -> Result<(), AppError> {
        if !(0..=600).contains(&settings.join_limit)
            || !(60..=86400).contains(&settings.pause_seconds)
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_join_controls(caller, community, settings)
            .await
    }

    pub async fn members(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<User>, AppError> {
        self.repo.members(caller, community).await
    }

    pub async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        mut query: crate::ports::CommunityMemberQuery,
    ) -> Result<crate::ports::CommunityMemberPage, AppError> {
        query.search = query.search.trim().to_owned();
        if query.search.chars().count() > 32 || query.search.chars().any(char::is_control) {
            return Err(AppError::InvalidSearch);
        }
        query.limit = query.limit.clamp(1, 100);
        self.repo.search_members(caller, community, query).await
    }

    pub async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError> {
        self.repo.leave(caller, community).await
    }

    pub async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        if caller == member {
            return Err(AppError::NotFound);
        }
        self.repo.remove_member(caller, community, member).await
    }

    pub async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        ttl_seconds: Option<i64>,
        max_uses: Option<i32>,
    ) -> Result<String, AppError> {
        if max_uses.is_some_and(|limit| limit < 1) {
            return Err(AppError::InvalidConversationRequest);
        }
        let expires_at = match ttl_seconds {
            Some(seconds) if seconds <= 0 => return Err(AppError::InvalidConversationRequest),
            Some(seconds) => {
                let ttl = Duration::seconds(seconds).min(self.config.max_invite_ttl);
                Some(self.clock.now() + ttl)
            }
            None => None,
        };
        let token = self.tokens.generate();
        self.repo
            .create_invite(
                caller,
                community,
                token.digest,
                self.clock.now(),
                expires_at,
                max_uses,
            )
            .await?;
        Ok(token.raw)
    }

    pub async fn join(&self, caller: UserId, invite: &str) -> Result<Community, AppError> {
        if invite.len() < 32 || invite.len() > 128 {
            return Err(AppError::NotFound);
        }
        self.repo
            .join(caller, self.tokens.digest(invite), self.clock.now())
            .await
    }

    pub async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: &str,
    ) -> Result<(), AppError> {
        if invite.len() < 32 || invite.len() > 128 {
            return Err(AppError::NotFound);
        }
        self.repo
            .revoke_invite(caller, community, self.tokens.digest(invite))
            .await
    }

    pub async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError> {
        self.repo
            .revoke_invite_by_id(caller, community, invite)
            .await
    }

    pub async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError> {
        self.repo.list_invites(caller, community).await
    }
}
