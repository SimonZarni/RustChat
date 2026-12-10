//! Wire formats of the realtime protocol.

use super::*;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ClientCommand {
    Subscribe {
        conversation_id: String,
    },
    Unsubscribe {
        conversation_id: String,
    },
    Typing {
        conversation_id: String,
        active: bool,
    },
    Ack {
        conversation_id: String,
        sequence: i64,
    },
}

#[derive(Serialize)]
pub(super) struct OutboundEvent<'a> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    pub(super) conversation_id: Uuid,
    pub(super) sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: EventPayload<'a>,
}

#[derive(Serialize)]
pub(super) struct EventPayload<'a> {
    pub(super) message_id: Uuid,
    pub(super) sender_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) webhook_name: Option<&'a str>,
    pub(super) client_message_id: Uuid,
    pub(super) reply_to_message_id: Option<Uuid>,
    pub(super) thread_root_id: Option<Uuid>,
    pub(super) also_in_channel: bool,
    pub(super) reply_count: i64,
    #[serde(with = "time::serde::rfc3339::option")]
    pub(super) last_reply_at: Option<time::OffsetDateTime>,
    pub(super) mentioned_user_ids: Vec<Uuid>,
    pub(super) content: &'a str,
    pub(super) edited_at: Option<time::OffsetDateTime>,
    pub(super) deleted_at: Option<time::OffsetDateTime>,
}

#[derive(Serialize)]
pub(super) struct ControlReply {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) conversation_id: Option<Uuid>,
    pub(super) code: Option<&'static str>,
}

#[derive(Serialize)]
pub(super) struct TypingEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    pub(super) conversation_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: TypingPayload,
}

#[derive(Serialize)]
pub(super) struct TypingPayload {
    pub(super) user_id: Uuid,
}

#[derive(Serialize)]
pub(super) struct ReadCursorEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    pub(super) conversation_id: Uuid,
    pub(super) sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: ReadCursorPayload,
}

#[derive(Serialize)]
pub(super) struct ReadCursorPayload {
    pub(super) user_id: Uuid,
    pub(super) sequence: i64,
}

#[derive(Serialize)]
pub(super) struct ReactionEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    pub(super) conversation_id: Uuid,
    pub(super) sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: ReactionPayload,
}

#[derive(Serialize)]
pub(super) struct ReactionPayload {
    pub(super) message_id: Uuid,
    pub(super) user_id: Uuid,
    pub(super) emoji: String,
}

#[derive(Serialize)]
pub(super) struct DeliveryAckReply {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) conversation_id: Uuid,
    pub(super) sequence: i64,
}

#[derive(Serialize)]
pub(super) struct DeliveryCursorEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    pub(super) conversation_id: Uuid,
    pub(super) sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: ReadCursorPayload,
}

#[derive(Serialize)]
pub(super) struct PresenceEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: PresencePayload,
}

#[derive(Serialize)]
pub(super) struct PresencePayload {
    pub(super) user_id: Uuid,
    pub(super) online: Option<bool>,
}

#[derive(Serialize)]
pub(super) struct CommunityUpdateEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: CommunityUpdatePayload,
}

#[derive(Serialize)]
pub(super) struct CommunityUpdatePayload {
    pub(super) community_id: Uuid,
}

#[derive(Serialize)]
pub(super) struct NotificationEnvelope {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    pub(super) version: u8,
    pub(super) event_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub(super) occurred_at: time::OffsetDateTime,
    pub(super) payload: NotificationPayload,
}

#[derive(Serialize)]
pub(super) struct NotificationPayload {
    pub(super) kind: String,
}

pub(super) fn notification_envelope(event: &crate::NotificationEvent) -> NotificationEnvelope {
    NotificationEnvelope {
        kind: if event.kind == "conversation_activity" {
            "conversation.activity"
        } else {
            "notification.created"
        },
        version: 1,
        event_id: event.event_id,
        occurred_at: event.occurred_at,
        payload: NotificationPayload {
            kind: event.kind.clone(),
        },
    }
}

pub(super) fn community_update_envelope(event: &crate::CommunityEvent) -> CommunityUpdateEnvelope {
    CommunityUpdateEnvelope {
        kind: event.kind,
        version: 1,
        event_id: Uuid::now_v7(),
        occurred_at: event.occurred_at,
        payload: CommunityUpdatePayload {
            community_id: event.community_id,
        },
    }
}

pub(super) fn presence_envelope(event: &crate::PresenceEvent) -> PresenceEnvelope {
    PresenceEnvelope {
        kind: "presence.updated",
        version: 1,
        event_id: Uuid::now_v7(),
        occurred_at: event.occurred_at,
        payload: PresencePayload {
            user_id: event.user_id,
            online: event.online,
        },
    }
}

pub(super) fn thread_update_for(message: &DomainMessage) -> Option<serde_json::Value> {
    let root = message.thread_root_id?;
    Some(serde_json::json!({
        "type": "thread.updated", "version": 1,
        "event_id": message.id.as_uuid(),
        "conversation_id": message.conversation_id.as_uuid(),
        "sequence": message.sequence,
        "payload": { "thread_root_id": root.as_uuid() }
    }))
}

pub(super) fn event_for(message: &DomainMessage) -> OutboundEvent<'_> {
    OutboundEvent {
        kind: if message.deleted_at.is_some() {
            "message.deleted"
        } else if message.edited_at.is_some() {
            "message.updated"
        } else {
            "message.created"
        },
        version: 1,
        event_id: message.id.as_uuid(),
        conversation_id: message.conversation_id.as_uuid(),
        sequence: message.sequence,
        occurred_at: message.created_at,
        payload: EventPayload {
            message_id: message.id.as_uuid(),
            sender_id: message.sender_id.map(|id| id.as_uuid()),
            webhook_name: message.webhook_name.as_deref(),
            client_message_id: message.client_message_id,
            reply_to_message_id: message.reply_to_message_id.map(|id| id.as_uuid()),
            thread_root_id: message.thread_root_id.map(|id| id.as_uuid()),
            also_in_channel: message.also_in_channel,
            reply_count: message.thread_reply_count,
            last_reply_at: message.thread_last_reply_at,
            mentioned_user_ids: message
                .mentioned_user_ids
                .iter()
                .map(|id| id.as_uuid())
                .collect(),
            content: message.content.as_str(),
            edited_at: message.edited_at,
            deleted_at: message.deleted_at,
        },
    }
}
