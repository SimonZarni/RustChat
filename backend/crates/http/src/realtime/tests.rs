use super::*;
use rustchat_domain::{identity::MessageId, message::MessageContent};
use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};
use time::OffsetDateTime;

struct StalledSink;

impl futures_util::Sink<WsMessage> for StalledSink {
    type Error = Infallible;

    fn poll_ready(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Pending
    }

    fn start_send(self: Pin<&mut Self>, _item: WsMessage) -> Result<(), Self::Error> {
        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Pending
    }

    fn poll_close(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Pending
    }
}

#[tokio::test]
async fn stalled_socket_send_times_out() {
    let sent = send_frame_with_timeout(
        &mut StalledSink,
        WsMessage::Ping(Vec::new().into()),
        Duration::from_millis(10),
    )
    .await;
    assert!(!sent);
}

#[test]
fn message_event_matches_the_versioned_realtime_envelope() {
    let reply_to_message_id = MessageId::new();
    let mut message = DomainMessage {
        id: MessageId::new(),
        conversation_id: ConversationId::new(),
        sender_id: Some(UserId::new()),
        webhook_name: None,
        sequence: 17,
        client_message_id: Uuid::now_v7(),
        reply_to_message_id: Some(reply_to_message_id),
        thread_root_id: None,
        also_in_channel: false,
        thread_reply_count: 0,
        thread_last_reply_at: None,
        mentioned_user_ids: vec![UserId::new()],
        content: MessageContent::parse("hello".into()).unwrap(),
        created_at: OffsetDateTime::UNIX_EPOCH,
        edited_at: None,
        deleted_at: None,
    };
    let json = serde_json::to_value(event_for(&message)).unwrap();
    assert_eq!(json["type"], "message.created");
    assert_eq!(json["version"], 1);
    assert_eq!(json["event_id"], message.id.as_uuid().to_string());
    assert_eq!(
        json["conversation_id"],
        message.conversation_id.as_uuid().to_string()
    );
    assert_eq!(json["sequence"], 17);
    assert_eq!(json["payload"]["content"], "hello");
    assert!(thread_update_for(&message).is_none());
    message.thread_root_id = Some(reply_to_message_id);
    let update = thread_update_for(&message).unwrap();
    assert_eq!(update["type"], "thread.updated");
    assert_eq!(
        update["payload"]["thread_root_id"],
        reply_to_message_id.as_uuid().to_string()
    );
    assert_eq!(
        json["payload"]["reply_to_message_id"],
        reply_to_message_id.as_uuid().to_string()
    );
    assert_eq!(
        json["payload"]["mentioned_user_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn socket_controls_reject_unknown_fields() {
    assert!(
        serde_json::from_str::<ClientCommand>(
            r#"{"type":"subscribe","conversation_id":"01900000-0000-7000-8000-000000000001"}"#
        )
        .is_ok()
    );
    assert!(
        serde_json::from_str::<ClientCommand>(
            r#"{"type":"subscribe","conversation_id":"x","admin":true}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<ClientCommand>(
        r#"{"type":"typing","conversation_id":"01900000-0000-7000-8000-000000000001","active":true}"#
    ).is_ok());
    assert!(serde_json::from_str::<ClientCommand>(
        r#"{"type":"ack","conversation_id":"01900000-0000-7000-8000-000000000001","sequence":42}"#
    ).is_ok());
}

#[test]
fn typing_event_is_ephemeral_and_identifies_only_its_sender() {
    let user_id = UserId::new().as_uuid();
    let event = TypingEnvelope {
        kind: "typing.started",
        version: 1,
        event_id: Uuid::now_v7(),
        conversation_id: ConversationId::new().as_uuid(),
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
        payload: TypingPayload { user_id },
    };
    let json = serde_json::to_value(event).unwrap();
    assert_eq!(json["type"], "typing.started");
    assert_eq!(json["payload"]["user_id"], user_id.to_string());
    assert!(json["payload"].get("content").is_none());
}

#[test]
fn reaction_event_uses_the_versioned_message_sequence_envelope() {
    let conversation_id = ConversationId::new().as_uuid();
    let message_id = MessageId::new().as_uuid();
    let user_id = UserId::new().as_uuid();
    let json = serde_json::to_value(ReactionEnvelope {
        kind: "reaction.added",
        version: 1,
        event_id: Uuid::now_v7(),
        conversation_id,
        sequence: 23,
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
        payload: ReactionPayload {
            message_id,
            user_id,
            emoji: "👍".to_owned(),
        },
    })
    .unwrap();
    assert_eq!(json["type"], "reaction.added");
    assert_eq!(json["version"], 1);
    assert_eq!(json["conversation_id"], conversation_id.to_string());
    assert_eq!(json["sequence"], 23);
    assert_eq!(json["payload"]["message_id"], message_id.to_string());
    assert_eq!(json["payload"]["user_id"], user_id.to_string());
    assert_eq!(json["payload"]["emoji"], "👍");
}

#[test]
fn delivery_cursor_event_contains_the_acknowledged_member_and_sequence() {
    let conversation_id = ConversationId::new().as_uuid();
    let user_id = UserId::new().as_uuid();
    let json = serde_json::to_value(DeliveryCursorEnvelope {
        kind: "delivery_cursor.updated",
        version: 1,
        event_id: Uuid::now_v7(),
        conversation_id,
        sequence: 31,
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
        payload: ReadCursorPayload {
            user_id,
            sequence: 31,
        },
    })
    .unwrap();
    assert_eq!(json["type"], "delivery_cursor.updated");
    assert_eq!(json["conversation_id"], conversation_id.to_string());
    assert_eq!(json["sequence"], 31);
    assert_eq!(json["payload"]["user_id"], user_id.to_string());
    assert_eq!(json["payload"]["sequence"], 31);
}

#[test]
fn presence_event_carries_a_nullable_visibility_aware_status() {
    let user_id = UserId::new().as_uuid();
    let json = serde_json::to_value(presence_envelope(&crate::PresenceEvent {
        user_id,
        online: None,
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
    }))
    .unwrap();
    assert_eq!(json["type"], "presence.updated");
    assert_eq!(json["version"], 1);
    assert_eq!(json["payload"]["user_id"], user_id.to_string());
    assert_eq!(json["payload"]["online"], serde_json::Value::Null);
}

#[test]
fn community_update_event_identifies_scope_and_refresh_kind() {
    let community_id = Uuid::now_v7();
    let json = serde_json::to_value(community_update_envelope(&crate::CommunityEvent {
        community_id,
        kind: "channels.updated",
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
    }))
    .unwrap();
    assert_eq!(json["type"], "channels.updated");
    assert_eq!(json["version"], 1);
    assert_eq!(json["payload"]["community_id"], community_id.to_string());
}

#[test]
fn websocket_origins_must_match_the_allowlist_exactly() {
    let allowed = vec!["https://chat.example.test".to_owned()];
    let mut headers = HeaderMap::new();
    assert!(!origin_allowed(&headers, &allowed));
    headers.insert(header::ORIGIN, "https://chat.example.test".parse().unwrap());
    assert!(origin_allowed(&headers, &allowed));
    headers.insert(
        header::ORIGIN,
        "https://chat.example.test.evil".parse().unwrap(),
    );
    assert!(!origin_allowed(&headers, &allowed));
}
