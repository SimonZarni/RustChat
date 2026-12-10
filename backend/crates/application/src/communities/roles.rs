//! Roles and channel permission overrides.

use rustchat_domain::{
    community::Role,
    identity::{ChannelId, CommunityId, RoleId, UserId},
};

use crate::error::AppError;

use super::{ALL_PERMISSIONS, CommunityService};

impl CommunityService {
    pub async fn create_role(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        permissions: u64,
    ) -> Result<Role, AppError> {
        let name = name.trim();
        if !(2..=32).contains(&name.chars().count()) || permissions & !ALL_PERMISSIONS != 0 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create_role(caller, community, name, permissions)
            .await
    }

    pub async fn roles(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Role>, AppError> {
        self.repo.list_roles(caller, community).await
    }

    pub async fn update_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
        name: &str,
        permissions: u64,
        position: i32,
    ) -> Result<Role, AppError> {
        let name = name.trim();
        if !(2..=32).contains(&name.chars().count())
            || permissions & !ALL_PERMISSIONS != 0
            || position < 1
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_role(caller, community, role, name, permissions, position)
            .await
    }

    pub async fn delete_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
    ) -> Result<(), AppError> {
        self.repo.delete_role(caller, community, role).await
    }

    pub async fn assign_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        self.repo.assign_role(caller, community, member, role).await
    }

    pub async fn remove_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        self.repo.remove_role(caller, community, member, role).await
    }

    pub async fn member_role_ids(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<Vec<uuid::Uuid>, AppError> {
        self.repo.member_role_ids(caller, community, member).await
    }

    pub async fn channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
    ) -> Result<(u64, u64, i64), AppError> {
        self.repo.channel_override(caller, channel, role).await
    }

    pub async fn set_channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
        allow: u64,
        deny: u64,
        expected_revision: Option<i64>,
    ) -> Result<rustchat_domain::identity::CommunityId, AppError> {
        if expected_revision.is_some_and(|revision| revision < 0) {
            return Err(AppError::InvalidConversationRequest);
        }
        if (allow | deny) & !ALL_PERMISSIONS != 0 || allow & deny != 0 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_channel_override(caller, channel, role, allow, deny, expected_revision)
            .await
    }
}
