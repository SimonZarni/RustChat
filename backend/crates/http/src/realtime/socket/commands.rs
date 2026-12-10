//! Frames from the client.

use rustchat_application::error::AppError;

use super::*;

impl Connection {
    pub(super) async fn on_frame(&mut self, frame: Option<Result<WsMessage, axum::Error>>) -> Flow {
        match frame {
            Some(Ok(WsMessage::Text(text))) => self.on_command(text.as_str()).await,
            Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => Flow::Break(()),
            Some(Ok(WsMessage::Ping(payload))) => self.send(WsMessage::Pong(payload)).await,
            Some(Ok(WsMessage::Pong(_))) => {
                self.last_pong_at = Instant::now();
                Flow::Continue(())
            }
            Some(Ok(WsMessage::Binary(_))) => {
                self.close(1003, "binary frames are not supported").await
            }
        }
    }

    async fn on_command(&mut self, text: &str) -> Flow {
        let Ok(command) = serde_json::from_str::<ClientCommand>(text) else {
            return self.close(1008, "invalid control message").await;
        };
        match command {
            ClientCommand::Subscribe { conversation_id } => {
                let id = self.parse_conversation(&conversation_id).await?;
                match id {
                    Some(id) => self.subscribe(id).await,
                    None => Flow::Continue(()),
                }
            }
            ClientCommand::Unsubscribe { conversation_id } => {
                let Some(id) = self.parse_conversation(&conversation_id).await? else {
                    return Flow::Continue(());
                };
                self.subscriptions.remove(&id);
                self.acknowledge("unsubscribed", id).await
            }
            ClientCommand::Typing {
                conversation_id,
                active,
            } => match self.parse_conversation(&conversation_id).await? {
                Some(id) => self.typing(id, active).await,
                None => Flow::Continue(()),
            },
            ClientCommand::Ack {
                conversation_id,
                sequence,
            } => match self.parse_conversation(&conversation_id).await? {
                Some(id) => self.delivery_ack(id, sequence).await,
                None => Flow::Continue(()),
            },
        }
    }

    /// `None` means the ID was unreadable and the client has been told so.
    async fn parse_conversation(&mut self, raw: &str) -> ControlFlow<(), Option<ConversationId>> {
        match Uuid::parse_str(raw) {
            Ok(id) => ControlFlow::Continue(Some(ConversationId::from_uuid(id))),
            Err(_) => {
                self.refuse(None, "BAD_REQUEST").await?;
                ControlFlow::Continue(None)
            }
        }
    }

    pub(super) async fn is_member(&self, id: ConversationId) -> bool {
        self.state.conversations.get(self.user_id, id).await.is_ok()
    }

    async fn subscribe(&mut self, id: ConversationId) -> Flow {
        if self.subscriptions.contains(&id) {
            return Flow::Continue(());
        }
        if self.subscriptions.len() >= MAX_SUBSCRIPTIONS {
            return self.refuse(Some(id), "SUBSCRIPTION_LIMIT").await;
        }
        if !self.is_member(id).await {
            return self.refuse(Some(id), "NOT_FOUND").await;
        }
        self.subscriptions.insert(id);
        self.acknowledge("subscribed", id).await?;
        self.send_presence_snapshot(id).await;
        Flow::Continue(())
    }

    /// Tells a new subscriber who else is online. A failed send stops the snapshot
    /// only; the next frame will notice a dead socket.
    async fn send_presence_snapshot(&mut self, id: ConversationId) {
        let Ok(members) = self
            .state
            .conversations
            .members_presence(self.user_id, id)
            .await
        else {
            return;
        };
        let ids: Vec<Uuid> = members
            .iter()
            .map(|(member, _)| member.id.as_uuid())
            .collect();
        let online = self.state.presence.online_among(&ids).await;
        for (member, visible) in members {
            if member.id == self.user_id {
                continue;
            }
            let snapshot = crate::PresenceEvent {
                user_id: member.id.as_uuid(),
                online: visible.then(|| online.contains(&member.id.as_uuid())),
                occurred_at: time::OffsetDateTime::now_utc(),
            };
            if !send_presence(&mut self.outgoing, &snapshot).await {
                break;
            }
        }
    }

    async fn typing(&mut self, id: ConversationId, active: bool) -> Flow {
        if !self.subscriptions.contains(&id) || !self.is_member(id).await {
            return self.refuse(Some(id), "NOT_FOUND").await;
        }
        let now = Instant::now();
        // Starting to type is throttled; stopping is always passed on.
        let allowed = !active
            || self
                .typing_sent_at
                .get(&id)
                .is_none_or(|last| now.duration_since(*last) >= Duration::from_millis(700));
        if allowed {
            self.typing_sent_at.insert(id, now);
            self.state.publish_typing(crate::TypingEvent {
                conversation_id: id.as_uuid(),
                user_id: self.user_id.as_uuid(),
                active,
                occurred_at: time::OffsetDateTime::now_utc(),
            });
        }
        self.acknowledge("typing_ack", id).await
    }

    async fn delivery_ack(&mut self, id: ConversationId, sequence: i64) -> Flow {
        if !self.subscriptions.contains(&id) {
            return self.refuse(Some(id), "NOT_FOUND").await;
        }
        let advanced = self
            .state
            .messages
            .advance_delivery_cursor(self.user_id, id, sequence)
            .await;
        let cursor = match advanced {
            Ok(cursor) => cursor,
            Err(AppError::NotFound) => return self.refuse(Some(id), "NOT_FOUND").await,
            Err(AppError::InvalidDeliveryCursor) => {
                return self.refuse(Some(id), "INVALID_DELIVERY_CURSOR").await;
            }
            Err(_) => return self.close(1011, "delivery acknowledgement failed").await,
        };
        if cursor.advanced {
            self.state
                .publish_delivery_cursor(crate::DeliveryCursorEvent {
                    conversation_id: id.as_uuid(),
                    user_id: self.user_id.as_uuid(),
                    sequence: cursor.sequence,
                    occurred_at: cursor.updated_at,
                });
        }
        let reply = DeliveryAckReply {
            kind: "delivery_ack",
            conversation_id: id.as_uuid(),
            sequence: cursor.sequence,
        };
        match serde_json::to_string(&reply) {
            Ok(text) => self.send(WsMessage::Text(text.into())).await,
            Err(_) => Flow::Break(()),
        }
    }
}
