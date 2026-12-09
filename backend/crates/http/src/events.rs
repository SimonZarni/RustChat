//! Realtime event payloads published on the in-process buses.

use uuid::Uuid;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TypingEvent {
    pub conversation_id: Uuid,
    pub user_id: Uuid,
    pub active: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReadCursorEvent {
    pub conversation_id: Uuid,
    pub user_id: Uuid,
    pub sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReactionEvent {
    pub conversation_id: Uuid,
    pub message_id: Uuid,
    pub user_id: Uuid,
    pub sequence: i64,
    pub emoji: String,
    pub added: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}

/// A content-free hint; clients reload their authorized list of pins.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PinEvent {
    pub conversation_id: Uuid,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeliveryCursorEvent {
    pub conversation_id: Uuid,
    pub user_id: Uuid,
    pub sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PresenceEvent {
    pub user_id: Uuid,
    /// `None` clears a previously visible status when the user hides presence.
    pub online: Option<bool>,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CommunityEvent {
    pub community_id: Uuid,
    /// `members.updated` or `channels.updated`.
    pub kind: &'static str,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct NotificationEvent {
    pub event_id: Uuid,
    pub recipient_id: Uuid,
    pub kind: String,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: time::OffsetDateTime,
}
