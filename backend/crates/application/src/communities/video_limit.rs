//! Keeping a room within its limit of simultaneous video streams.

use rustchat_domain::identity::UserId;

use crate::{error::AppError, ports::VoiceRooms};

use super::{ALL_PERMISSIONS, CommunityService, MediaSource, VoiceRoomName, publish_sources};

impl CommunityService {
    /// Called after someone publishes video. When that puts the room over
    /// `limit`, their video is stopped and their permission then given back, so
    /// they can try again once there is space. Returns whether it was stopped.
    pub async fn enforce_video_limit(
        &self,
        room: VoiceRoomName,
        publisher: UserId,
        limit: u32,
        rooms: &dyn VoiceRooms,
    ) -> Result<bool, AppError> {
        let name = room.to_string();
        if rooms.video_streams(&name).await? <= limit {
            return Ok(false);
        }
        rooms
            .set_publish_sources(&name, publisher, &[MediaSource::Microphone])
            .await?;
        let permissions = match room {
            VoiceRoomName::Channel(channel) => {
                self.repo.voice_permissions(publisher, channel).await?
            }
            // Members of a private conversation hold every media permission.
            VoiceRoomName::Conversation(_) => Some(ALL_PERMISSIONS),
        };
        if let Some(permissions) = permissions {
            rooms
                .set_publish_sources(&name, publisher, &publish_sources(true, permissions))
                .await?;
        }
        Ok(true)
    }
}
