//! Community membership, text-channel and role workflows.

mod channels;
mod directory;
mod media;
mod membership;
mod moderation_tools;
mod roles;
mod rooms;
mod sanctions;
mod video_limit;
mod voice_moderation;
mod webhooks;

use std::sync::Arc;

use time::Duration;

use crate::ports::{Clock, CommunityRepository, TokenService, Webhook};

/// Longest webhook name; the name is shown as the author of its messages.
pub const WEBHOOK_NAME_MAX_CHARS: usize = 80;

/// A webhook together with its secret, which is only ever shown at creation.
pub struct CreatedWebhook {
    pub webhook: Webhook,
    pub token: String,
}

pub const VIEW: u64 = 1;
pub const MANAGE_COMMUNITY: u64 = 2;
pub const MANAGE_CHANNELS: u64 = 4;
pub const MANAGE_ROLES: u64 = 8;
pub const MANAGE_MEMBERS: u64 = 16;
pub const CREATE_INVITES: u64 = 32;
pub const SEND_MESSAGES: u64 = 64;
pub const READ_MESSAGES: u64 = 128;
pub const MANAGE_MESSAGES: u64 = 256;
pub const CONNECT_VOICE: u64 = 512;
pub const USE_CAMERA: u64 = 1024;
pub const SHARE_SCREEN: u64 = 2048;
pub const ALL_PERMISSIONS: u64 = 4095;

pub use media::{MediaSource, publish_sources};
pub use rooms::VoiceRoomName;

#[derive(Clone, Copy)]
pub struct CommunityServiceConfig {
    pub max_invite_ttl: Duration,
}

pub struct CommunityService {
    repo: Arc<dyn CommunityRepository>,
    tokens: Arc<dyn TokenService>,
    clock: Arc<dyn Clock>,
    config: CommunityServiceConfig,
}

impl CommunityService {
    pub fn new(
        repo: Arc<dyn CommunityRepository>,
        tokens: Arc<dyn TokenService>,
        clock: Arc<dyn Clock>,
        config: CommunityServiceConfig,
    ) -> Self {
        Self {
            repo,
            tokens,
            clock,
            config,
        }
    }
}
