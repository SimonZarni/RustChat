//! Voice calls and voice-room events.

use rustchat_domain::identity::{ConversationId, UserId};
use time::OffsetDateTime;

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallInvitation {
    pub id: uuid::Uuid,
    pub conversation_id: uuid::Uuid,
    pub caller_id: uuid::Uuid,
    pub caller_username: String,
    pub response: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallProgress {
    pub pending: i64,
    pub accepted: i64,
    pub declined: i64,
    pub expired: bool,
    pub ended: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallParticipant {
    pub user_id: uuid::Uuid,
    pub username: String,
}

/// Who answered a call. Counts and names cover only recipients the viewer may
/// see: current conversation members with no block in either direction.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallOutcome {
    pub recipients: i64,
    pub accepted: Vec<VoiceCallParticipant>,
    pub declined: i64,
    pub no_answer: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallHistory {
    pub id: uuid::Uuid,
    pub caller_id: uuid::Uuid,
    pub caller_username: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When a second eligible participant joined the audio room.
    #[serde(with = "time::serde::rfc3339::option")]
    pub connected_at: Option<OffsetDateTime>,
    /// Seconds from `connected_at` until the last participant left. Absent
    /// until the audio session is known to have ended.
    pub duration_secs: Option<i64>,
    pub outcome: VoiceCallOutcome,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallHistoryPage {
    pub calls: Vec<VoiceCallHistory>,
    pub next_cursor: Option<String>,
}

/// A trusted event from the voice server about a conversation's audio room.
#[derive(Debug, Clone)]
pub enum VoiceRoomEvent {
    ParticipantJoined {
        conversation: ConversationId,
        user: UserId,
        at: OffsetDateTime,
    },
    ParticipantLeft {
        conversation: ConversationId,
        user: UserId,
        at: OffsetDateTime,
    },
    RoomFinished {
        conversation: ConversationId,
        at: OffsetDateTime,
    },
}
