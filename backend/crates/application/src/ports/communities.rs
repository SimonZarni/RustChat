//! Communities, channels, roles, members and incoming webhooks.

mod channels;
mod directory;
mod membership;
mod moderation_tools;
mod roles;
mod sanctions;
mod voice_moderation;
mod webhooks;

pub use channels::CommunityChannels;
pub use directory::CommunityDirectory;
pub use membership::CommunityMembership;
pub use moderation_tools::CommunityModeration;
pub use roles::CommunityRoles;
pub use sanctions::CommunitySanctions;
pub use voice_moderation::{CommunityVoiceModeration, RestrictedMember, VideoRestrictions};
pub use webhooks::CommunityWebhooks;

use rustchat_domain::identity::{ChannelId, CommunityId, RoleId, User, UserId, WebhookId};
use time::OffsetDateTime;

/// An incoming webhook as managers see it. The secret is never part of it.
#[derive(Debug, Clone)]
pub struct Webhook {
    pub id: WebhookId,
    pub community_id: CommunityId,
    pub channel_id: ChannelId,
    pub name: String,
    pub created_by: Option<UserId>,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy)]
pub struct SpamSettings {
    pub message_limit: i32,
    pub new_member_limit: i32,
    pub new_member_hours: i32,
    pub mention_limit: i32,
    pub duplicate_limit: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct JoinControls {
    pub join_limit: i32,
    pub pause_seconds: i32,
    pub paused_until: Option<OffsetDateTime>,
}

pub struct CommunityMemberQuery {
    pub search: String,
    pub role_id: Option<RoleId>,
    pub timed_out: bool,
    pub after: Option<(String, uuid::Uuid)>,
    pub limit: usize,
}

pub struct CommunityMemberItem {
    pub user: User,
    pub timed_out: Option<bool>,
}

pub struct CommunityMemberPage {
    pub members: Vec<CommunityMemberItem>,
    pub next_cursor: Option<(String, uuid::Uuid)>,
    pub can_manage_members: bool,
}

/// Everything the community use cases need from storage. Each area is its own trait;
/// any type implementing all of them is a `CommunityRepository`.
pub trait CommunityRepository:
    CommunityDirectory
    + CommunityMembership
    + CommunityChannels
    + CommunityRoles
    + CommunitySanctions
    + CommunityModeration
    + CommunityWebhooks
    + CommunityVoiceModeration
{
}

impl<T> CommunityRepository for T where
    T: CommunityDirectory
        + CommunityMembership
        + CommunityChannels
        + CommunityRoles
        + CommunitySanctions
        + CommunityModeration
        + CommunityWebhooks
        + CommunityVoiceModeration
{
}
