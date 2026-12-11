//! Channels, categories and slow mode.

use rustchat_domain::{
    community::{Category, Channel, ChannelType},
    identity::{CategoryId, ChannelId, CommunityId, UserId},
};

use crate::error::AppError;

use super::CommunityService;

impl CommunityService {
    pub async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError> {
        self.repo.get_slow_mode(caller, community, channel).await
    }

    pub async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError> {
        if !(0..=21_600).contains(&seconds) {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_slow_mode(caller, community, channel, seconds)
            .await
    }

    #[allow(clippy::too_many_arguments)] // Mirrors the channel creation request fields.
    pub async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
    ) -> Result<Channel, AppError> {
        let name = name.trim().to_ascii_lowercase();
        let description = description.trim();
        if !(1..=64).contains(&name.len())
            || !name.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
            || description.chars().count() > 280
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create_channel(
                caller,
                community,
                &name,
                description,
                category,
                read_only,
                channel_type,
                self.clock.now(),
            )
            .await
    }

    pub async fn channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError> {
        self.repo.list_channels(caller, community).await
    }

    /// The caller's permissions in a voice channel they may join, or `None`.
    pub async fn voice_permissions(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<Option<u64>, AppError> {
        self.repo.voice_permissions(caller, channel).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        position: i32,
    ) -> Result<Channel, AppError> {
        let name = name.trim().to_ascii_lowercase();
        let description = description.trim();
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
            || description.chars().count() > 280
            || position < 0
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_channel(
                caller,
                channel,
                &name,
                description,
                category,
                read_only,
                position,
            )
            .await
    }

    pub async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError> {
        let name = name.trim();
        if !(1..=64).contains(&name.chars().count()) {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo.create_category(caller, community, name).await
    }

    pub async fn categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError> {
        self.repo.list_categories(caller, community).await
    }

    pub async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError> {
        let name = name.trim();
        if !(1..=64).contains(&name.chars().count()) || position < 0 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_category(caller, category, name, position)
            .await
    }

    pub async fn delete_category(
        &self,
        caller: UserId,
        category: CategoryId,
    ) -> Result<(), AppError> {
        self.repo.delete_category(caller, category).await
    }

    pub async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError> {
        self.repo.delete_channel(caller, channel).await
    }
}
