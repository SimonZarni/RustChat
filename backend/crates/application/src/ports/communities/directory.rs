//! Creating, listing, updating, transferring and deleting communities.

use async_trait::async_trait;
use rustchat_domain::{
    community::Community,
    identity::{CommunityId, UserId},
};
use time::OffsetDateTime;

use crate::error::AppError;

#[async_trait]
pub trait CommunityDirectory: Send + Sync {
    async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
        now: OffsetDateTime,
    ) -> Result<Community, AppError>;
    async fn list_for_member(&self, caller: UserId) -> Result<Vec<Community>, AppError>;
    async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError>;
    async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
    ) -> Result<(), AppError>;
    async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<(), AppError>;
}
