//! Creating, listing, updating, transferring and deleting communities.

use rustchat_domain::{
    community::Community,
    identity::{CommunityId, UserId},
};

use crate::error::AppError;

use super::CommunityService;

impl CommunityService {
    pub async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError> {
        let name = name.trim();
        let description = description.trim();
        if !(2..=80).contains(&name.chars().count()) || description.chars().count() > 500 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create(owner, name, description, self.clock.now())
            .await
    }

    pub async fn list(&self, caller: UserId) -> Result<Vec<Community>, AppError> {
        self.repo.list_for_member(caller).await
    }

    pub async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError> {
        let name = name.trim();
        let description = description.trim();
        if !(2..=80).contains(&name.chars().count()) || description.chars().count() > 500 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_settings(caller, community, name, description)
            .await
    }

    pub async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
        confirmed: bool,
    ) -> Result<(), AppError> {
        if !confirmed || caller == new_owner {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .transfer_ownership(caller, community, new_owner)
            .await
    }

    pub async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
        confirmed: bool,
    ) -> Result<(), AppError> {
        if !confirmed {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo.delete_community(caller, community).await
    }
}
