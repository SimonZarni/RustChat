//! Server events passed on to the client, filtered to what it may see.

use rustchat_domain::identity::CommunityId;

use super::*;

impl Connection {
    /// Unwraps a received event. A receiver that fell behind closes the socket with
    /// `on_lag`, or skips ahead when losing events of that kind is harmless.
    async fn accept<T>(
        &mut self,
        received: Result<T, RecvError>,
        on_lag: Option<&'static str>,
    ) -> ControlFlow<(), Option<T>> {
        match (received, on_lag) {
            (Ok(event), _) => ControlFlow::Continue(Some(event)),
            (Err(RecvError::Lagged(_)), None) => ControlFlow::Continue(None),
            (Err(RecvError::Lagged(_)), Some(reason)) => {
                self.close(1013, reason).await?;
                ControlFlow::Continue(None)
            }
            (Err(RecvError::Closed), _) => ControlFlow::Break(()),
        }
    }

    fn subscribed_to(&self, conversation: Uuid) -> bool {
        self.subscriptions
            .iter()
            .any(|id| id.as_uuid() == conversation)
    }

    /// Subscribed, and the event was caused by somebody else.
    fn caused_by_another(&self, conversation: Uuid, author: Uuid) -> bool {
        self.subscribed_to(conversation) && author != self.user_id.as_uuid()
    }

    pub(super) async fn on_message(&mut self, received: Result<DomainMessage, RecvError>) -> Flow {
        let lag = Some("reconnect and sync missed messages");
        let Some(message) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        if !self.subscriptions.contains(&message.conversation_id) {
            return Flow::Continue(());
        }
        self.emit(&event_for(&message)).await?;
        match thread_update_for(&message) {
            Some(summary) => self.send(WsMessage::Text(summary.to_string().into())).await,
            None => Flow::Continue(()),
        }
    }

    pub(super) async fn on_typing(
        &mut self,
        received: Result<crate::TypingEvent, RecvError>,
    ) -> Flow {
        let Some(event) = self.accept(received, None).await? else {
            return Flow::Continue(());
        };
        if !self.caused_by_another(event.conversation_id, event.user_id) {
            return Flow::Continue(());
        }
        self.emit(&TypingEnvelope {
            kind: if event.active {
                "typing.started"
            } else {
                "typing.stopped"
            },
            version: 1,
            event_id: Uuid::now_v7(),
            conversation_id: event.conversation_id,
            occurred_at: event.occurred_at,
            payload: TypingPayload {
                user_id: event.user_id,
            },
        })
        .await
    }

    pub(super) async fn on_read_cursor(
        &mut self,
        received: Result<crate::ReadCursorEvent, RecvError>,
    ) -> Flow {
        let lag = Some("reconnect and sync missed read cursors");
        let Some(event) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        if !self.caused_by_another(event.conversation_id, event.user_id) {
            return Flow::Continue(());
        }
        self.emit(&ReadCursorEnvelope {
            kind: "read_cursor.updated",
            version: 1,
            event_id: Uuid::now_v7(),
            conversation_id: event.conversation_id,
            sequence: event.sequence,
            occurred_at: event.occurred_at,
            payload: ReadCursorPayload {
                user_id: event.user_id,
                sequence: event.sequence,
            },
        })
        .await
    }

    pub(super) async fn on_pins(&mut self, received: Result<crate::PinEvent, RecvError>) -> Flow {
        let lag = Some("reconnect and sync pins");
        let Some(event) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        let conversation = ConversationId::from_uuid(event.conversation_id);
        if !self.subscribed_to(event.conversation_id) || !self.is_member(conversation).await {
            return Flow::Continue(());
        }
        let envelope = serde_json::json!({"type":"pins.updated", "version":1, "conversation_id":event.conversation_id});
        self.send(WsMessage::Text(envelope.to_string().into()))
            .await
    }

    pub(super) async fn on_reaction(
        &mut self,
        received: Result<crate::ReactionEvent, RecvError>,
    ) -> Flow {
        let lag = Some("reconnect and sync missed reactions");
        let Some(event) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        if !self.caused_by_another(event.conversation_id, event.user_id) {
            return Flow::Continue(());
        }
        self.emit(&ReactionEnvelope {
            kind: if event.added {
                "reaction.added"
            } else {
                "reaction.removed"
            },
            version: 1,
            event_id: Uuid::now_v7(),
            conversation_id: event.conversation_id,
            sequence: event.sequence,
            occurred_at: event.occurred_at,
            payload: ReactionPayload {
                message_id: event.message_id,
                user_id: event.user_id,
                emoji: event.emoji,
            },
        })
        .await
    }

    pub(super) async fn on_delivery_cursor(
        &mut self,
        received: Result<crate::DeliveryCursorEvent, RecvError>,
    ) -> Flow {
        let lag = Some("reconnect and sync missed delivery cursors");
        let Some(event) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        if !self.caused_by_another(event.conversation_id, event.user_id) {
            return Flow::Continue(());
        }
        self.emit(&DeliveryCursorEnvelope {
            kind: "delivery_cursor.updated",
            version: 1,
            event_id: Uuid::now_v7(),
            conversation_id: event.conversation_id,
            sequence: event.sequence,
            occurred_at: event.occurred_at,
            payload: ReadCursorPayload {
                user_id: event.user_id,
                sequence: event.sequence,
            },
        })
        .await
    }

    pub(super) async fn on_presence(
        &mut self,
        received: Result<crate::PresenceEvent, RecvError>,
    ) -> Flow {
        let Some(event) = self.accept(received, None).await? else {
            return Flow::Continue(());
        };
        if event.user_id == self.user_id.as_uuid() {
            return Flow::Continue(());
        }
        let target = UserId::from_uuid(event.user_id);
        // A status is only revealed if its owner allows it; "unknown" needs no check.
        if event.online.is_some() && !self.shows_presence(target).await {
            return Flow::Continue(());
        }
        let related = self
            .state
            .conversations
            .share_conversation(self.user_id, target)
            .await
            .unwrap_or(false);
        if !related {
            return Flow::Continue(());
        }
        continue_if(send_presence(&mut self.outgoing, &event).await)
    }

    pub(super) async fn on_community(
        &mut self,
        received: Result<crate::CommunityEvent, RecvError>,
    ) -> Flow {
        let lag = Some("reconnect and reload community state");
        let Some(event) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        let community = CommunityId::from_uuid(event.community_id);
        let member = self
            .state
            .communities
            .members(self.user_id, community)
            .await;
        if member.is_err() {
            return Flow::Continue(());
        }
        self.emit(&community_update_envelope(&event)).await
    }

    pub(super) async fn on_notification(
        &mut self,
        received: Result<crate::NotificationEvent, RecvError>,
    ) -> Flow {
        let lag = Some("reconnect and refresh notifications");
        let Some(event) = self.accept(received, lag).await? else {
            return Flow::Continue(());
        };
        if event.recipient_id != self.user_id.as_uuid() {
            return Flow::Continue(());
        }
        self.emit(&notification_envelope(&event)).await
    }
}
