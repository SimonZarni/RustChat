//! Channels, categories and slow mode.

use async_trait::async_trait;
use rustchat_domain::{
    community::{Category, Channel, ChannelType},
    identity::{CategoryId, ChannelId, CommunityId, UserId},
};
use time::OffsetDateTime;

use crate::error::AppError;

#[async_trait]
pub trait CommunityChannels: Send + Sync {
    async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError>;
    async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
        now: OffsetDateTime,
    ) -> Result<Channel, AppError>;
    async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError>;
    async fn list_categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError>;
    async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError>;
    async fn delete_category(&self, caller: UserId, category: CategoryId) -> Result<(), AppError>;
    async fn list_channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError>;
    async fn voice_permissions(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<Option<u64>, AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        position: i32,
    ) -> Result<Channel, AppError>;
    async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError>;
}
