//! Stopping video in voice rooms: by a moderator, or because a room is full.

use rustchat_domain::identity::{ChannelId, UserId};

use crate::{
    error::AppError,
    ports::{VideoRestrictions, VoiceRooms},
};

use super::{CommunityService, MediaSource, VoiceRoomName, publish_sources};

impl CommunityService {
    pub async fn video_restrictions(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<VideoRestrictions, AppError> {
        self.repo.video_restrictions(caller, channel).await
    }

    /// Records the block first, so it holds even if the voice server cannot be
    /// reached; repeating the call then finishes stopping the video.
    pub async fn restrict_video(
        &self,
        caller: UserId,
        channel: ChannelId,
        member: UserId,
        rooms: &dyn VoiceRooms,
    ) -> Result<(), AppError> {
        self.repo
            .restrict_video(caller, channel, member, self.clock.now())
            .await?;
        let room = VoiceRoomName::Channel(channel).to_string();
        rooms
            .set_publish_sources(&room, member, &[MediaSource::Microphone])
            .await
    }

    pub async fn restore_video(
        &self,
        caller: UserId,
        channel: ChannelId,
        member: UserId,
        video_enabled: bool,
        rooms: &dyn VoiceRooms,
    ) -> Result<(), AppError> {
        self.repo
            .restore_video(caller, channel, member, self.clock.now())
            .await?;
        // A member who may no longer join has nothing to give back.
        let Some(permissions) = self.repo.voice_permissions(member, channel).await? else {
            return Ok(());
        };
        let room = VoiceRoomName::Channel(channel).to_string();
        rooms
            .set_publish_sources(&room, member, &publish_sources(video_enabled, permissions))
            .await
    }
}
