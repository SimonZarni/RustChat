//! How voice rooms are named on the voice server.

use std::fmt;

use rustchat_domain::identity::{ChannelId, ConversationId};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceRoomName {
    /// A community voice channel.
    Channel(ChannelId),
    /// A call in a direct or group conversation.
    Conversation(ConversationId),
}

impl VoiceRoomName {
    /// `None` for a room this application did not name.
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(raw) = name.strip_prefix("rustchat-conv-") {
            let id = Uuid::parse_str(raw).ok()?;
            return Some(Self::Conversation(ConversationId::from_uuid(id)));
        }
        let id = Uuid::parse_str(name.strip_prefix("rustchat-")?).ok()?;
        Some(Self::Channel(ChannelId::from_uuid(id)))
    }
}

impl fmt::Display for VoiceRoomName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Channel(id) => write!(formatter, "rustchat-{}", id.as_uuid()),
            Self::Conversation(id) => write!(formatter, "rustchat-conv-{}", id.as_uuid()),
        }
    }
}

#[cfg(test)]
mod tests;
