//! Members, invites, joining and join controls.

use async_trait::async_trait;
use rustchat_domain::{
    community::Community,
    identity::{CommunityId, User, UserId},
};
use time::OffsetDateTime;

use crate::error::AppError;

use crate::ports::TokenDigest;

use super::{CommunityMemberPage, CommunityMemberQuery, JoinControls};

#[async_trait]
pub trait CommunityMembership: Send + Sync {
    async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<JoinControls, AppError>;
    async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: JoinControls,
    ) -> Result<(), AppError>;
    async fn members(&self, caller: UserId, community: CommunityId) -> Result<Vec<User>, AppError>;
    async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        query: CommunityMemberQuery,
    ) -> Result<CommunityMemberPage, AppError>;
    async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError>;
    async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
        max_uses: Option<i32>,
    ) -> Result<(), AppError>;
    async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError>;
    async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
    ) -> Result<(), AppError>;
    async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError>;
    async fn join(
        &self,
        caller: UserId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Community, AppError>;
}
