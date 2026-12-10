//! The per-connection WebSocket loop.

use super::*;

#[expect(clippy::too_many_lines, reason = "predates the limit")]
pub(super) async fn run_socket(socket: WebSocket, state: AppState, user_id: UserId, token: String) {
    let (mut outgoing, mut incoming) = socket.split();
    let mut events = state.events.subscribe();
    let mut subscriptions = HashSet::<ConversationId>::new();
    let mut typing_sent_at = HashMap::<ConversationId, Instant>::new();
    let mut typing_events = state.typing_events.subscribe();
    let mut read_cursor_events = state.read_cursor_events.subscribe();
    let mut reaction_events = state.reaction_events.subscribe();
    let mut pin_events = state.pin_events.subscribe();
    let mut delivery_cursor_events = state.delivery_cursor_events.subscribe();
    let mut presence_events = state.presence_events.subscribe();
    let mut community_events = state.community_events.subscribe();
    let mut notification_events = state.notification_events.subscribe();
    let mut resync_events = state.resync_events.subscribe();
    let became_online = state.presence.connect(user_id.as_uuid()).await;
    if became_online
        && state
            .auth
            .privacy(user_id)
            .await
            .is_ok_and(|privacy| privacy.presence_visible)
    {
        state.publish_presence(crate::PresenceEvent {
            user_id: user_id.as_uuid(),
            online: Some(true),
            occurred_at: time::OffsetDateTime::now_utc(),
        });
    }
    let mut heartbeat = tokio::time::interval(HEARTBEAT_EVERY);
    let mut last_pong_at = Instant::now();
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let mut revalidate = tokio::time::interval(SESSION_REVALIDATE_EVERY);
    revalidate.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    revalidate.tick().await;

    loop {
        tokio::select! {
            frame = incoming.next() => {
                match frame {
                    Some(Ok(WsMessage::Text(text))) => {
                        let Ok(command) = serde_json::from_str::<ClientCommand>(text.as_str()) else {
                            close_socket(&mut outgoing, 1008, "invalid control message").await;
                            break;
                        };
                        match command {
                            ClientCommand::Subscribe { conversation_id } => {
                                let Ok(id) = Uuid::parse_str(&conversation_id).map(ConversationId::from_uuid) else {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: None, code: Some("BAD_REQUEST") }).await { break; }
                                    continue;
                                };
                                if subscriptions.contains(&id) { continue; }
                                if subscriptions.len() >= MAX_SUBSCRIPTIONS {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("SUBSCRIPTION_LIMIT") }).await { break; }
                                    continue;
                                }
                                if state.conversations.get(user_id, id).await.is_err() {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("NOT_FOUND") }).await { break; }
                                    continue;
                                }
                                subscriptions.insert(id);
                                if !send_control(&mut outgoing, ControlReply { kind: "subscribed", conversation_id: Some(id.as_uuid()), code: None }).await { break; }
                                if let Ok(members) = state.conversations.members_presence(user_id, id).await {
                                    let ids: Vec<Uuid> = members.iter().map(|(member, _)| member.id.as_uuid()).collect();
                                    let online = state.presence.online_among(&ids).await;
                                    for (member, visible) in members {
                                        if member.id == user_id { continue; }
                                        let snapshot = crate::PresenceEvent {
                                            user_id: member.id.as_uuid(),
                                            online: visible.then(|| online.contains(&member.id.as_uuid())),
                                            occurred_at: time::OffsetDateTime::now_utc(),
                                        };
                                        if !send_presence(&mut outgoing, &snapshot).await { break; }
                                    }
                                }
                            }
                            ClientCommand::Unsubscribe { conversation_id } => {
                                let Ok(id) = Uuid::parse_str(&conversation_id).map(ConversationId::from_uuid) else {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: None, code: Some("BAD_REQUEST") }).await { break; }
                                    continue;
                                };
                                subscriptions.remove(&id);
                                if !send_control(&mut outgoing, ControlReply { kind: "unsubscribed", conversation_id: Some(id.as_uuid()), code: None }).await { break; }
                            }
                            ClientCommand::Typing { conversation_id, active } => {
                                let Ok(id) = Uuid::parse_str(&conversation_id).map(ConversationId::from_uuid) else {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: None, code: Some("BAD_REQUEST") }).await { break; }
                                    continue;
                                };
                                if !subscriptions.contains(&id) || state.conversations.get(user_id, id).await.is_err() {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("NOT_FOUND") }).await { break; }
                                    continue;
                                }
                                let now = Instant::now();
                                let allowed = !active || typing_sent_at.get(&id).is_none_or(|last| now.duration_since(*last) >= Duration::from_millis(700));
                                if allowed {
                                    typing_sent_at.insert(id, now);
                                    state.publish_typing(crate::TypingEvent {
                                        conversation_id: id.as_uuid(),
                                        user_id: user_id.as_uuid(),
                                        active,
                                        occurred_at: time::OffsetDateTime::now_utc(),
                                    });
                                }
                                if !send_control(&mut outgoing, ControlReply { kind: "typing_ack", conversation_id: Some(id.as_uuid()), code: None }).await { break; }
                            }
                            ClientCommand::Ack { conversation_id, sequence } => {
                                let Ok(id) = Uuid::parse_str(&conversation_id).map(ConversationId::from_uuid) else {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: None, code: Some("BAD_REQUEST") }).await { break; }
                                    continue;
                                };
                                if !subscriptions.contains(&id) {
                                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("NOT_FOUND") }).await { break; }
                                    continue;
                                }
                                match state.messages.advance_delivery_cursor(user_id, id, sequence).await {
                                    Ok(cursor) => {
                                        if cursor.advanced {
                                            state.publish_delivery_cursor(crate::DeliveryCursorEvent {
                                                conversation_id: id.as_uuid(),
                                                user_id: user_id.as_uuid(),
                                                sequence: cursor.sequence,
                                                occurred_at: cursor.updated_at,
                                            });
                                        }
                                        let reply = DeliveryAckReply { kind: "delivery_ack", conversation_id: id.as_uuid(), sequence: cursor.sequence };
                                        let Ok(text) = serde_json::to_string(&reply) else { break; };
                                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                                    }
                                    Err(rustchat_application::error::AppError::NotFound) => {
                                        if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("NOT_FOUND") }).await { break; }
                                    }
                                    Err(rustchat_application::error::AppError::InvalidDeliveryCursor) => {
                                        if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("INVALID_DELIVERY_CURSOR") }).await { break; }
                                    }
                                    Err(_) => {
                                        close_socket(&mut outgoing, 1011, "delivery acknowledgement failed").await;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(WsMessage::Ping(payload))) => {
                        if !send_frame(&mut outgoing, WsMessage::Pong(payload)).await { break; }
                    }
                    Some(Ok(WsMessage::Pong(_))) => last_pong_at = Instant::now(),
                    Some(Ok(WsMessage::Binary(_))) => {
                        close_socket(&mut outgoing, 1003, "binary frames are not supported").await;
                        break;
                    }
                }
            }
            event = events.recv() => {
                match event {
                    Ok(message) if subscriptions.contains(&message.conversation_id) => {
                        let event = event_for(&message);
                        let Ok(text) = serde_json::to_string(&event) else {
                            close_socket(&mut outgoing, 1011, "event serialization failed").await;
                            break;
                        };
                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                        if let Some(summary) = thread_update_for(&message)
                            && !send_frame(&mut outgoing, WsMessage::Text(summary.to_string().into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and sync missed messages").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = typing_events.recv() => {
                match event {
                    Ok(event) if subscriptions.iter().any(|id| id.as_uuid() == event.conversation_id) && event.user_id != user_id.as_uuid() => {
                        let envelope = TypingEnvelope {
                            kind: if event.active { "typing.started" } else { "typing.stopped" },
                            version: 1,
                            event_id: Uuid::now_v7(),
                            conversation_id: event.conversation_id,
                            occurred_at: event.occurred_at,
                            payload: TypingPayload { user_id: event.user_id },
                        };
                        let Ok(text) = serde_json::to_string(&envelope) else {
                            close_socket(&mut outgoing, 1011, "event serialization failed").await;
                            break;
                        };
                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = read_cursor_events.recv() => {
                match event {
                    Ok(event) if subscriptions.iter().any(|id| id.as_uuid() == event.conversation_id) && event.user_id != user_id.as_uuid() => {
                        let envelope = ReadCursorEnvelope {
                            kind: "read_cursor.updated",
                            version: 1,
                            event_id: Uuid::now_v7(),
                            conversation_id: event.conversation_id,
                            sequence: event.sequence,
                            occurred_at: event.occurred_at,
                            payload: ReadCursorPayload { user_id: event.user_id, sequence: event.sequence },
                        };
                        let Ok(text) = serde_json::to_string(&envelope) else {
                            close_socket(&mut outgoing, 1011, "event serialization failed").await;
                            break;
                        };
                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and sync missed read cursors").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = pin_events.recv() => {
                match event {
                    Ok(event) if subscriptions.iter().any(|id| id.as_uuid() == event.conversation_id)
                        && state.conversations.get(user_id, ConversationId::from_uuid(event.conversation_id)).await.is_ok() => {
                        let envelope = serde_json::json!({"type":"pins.updated", "version":1, "conversation_id":event.conversation_id});
                        if !send_frame(&mut outgoing, WsMessage::Text(envelope.to_string().into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and sync pins").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = reaction_events.recv() => {
                match event {
                    Ok(event) if subscriptions.iter().any(|id| id.as_uuid() == event.conversation_id) && event.user_id != user_id.as_uuid() => {
                        let envelope = ReactionEnvelope {
                            kind: if event.added { "reaction.added" } else { "reaction.removed" },
                            version: 1,
                            event_id: Uuid::now_v7(),
                            conversation_id: event.conversation_id,
                            sequence: event.sequence,
                            occurred_at: event.occurred_at,
                            payload: ReactionPayload { message_id: event.message_id, user_id: event.user_id, emoji: event.emoji },
                        };
                        let Ok(text) = serde_json::to_string(&envelope) else {
                            close_socket(&mut outgoing, 1011, "event serialization failed").await;
                            break;
                        };
                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and sync missed reactions").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = delivery_cursor_events.recv() => {
                match event {
                    Ok(event) if subscriptions.iter().any(|id| id.as_uuid() == event.conversation_id) && event.user_id != user_id.as_uuid() => {
                        let envelope = DeliveryCursorEnvelope {
                            kind: "delivery_cursor.updated",
                            version: 1,
                            event_id: Uuid::now_v7(),
                            conversation_id: event.conversation_id,
                            sequence: event.sequence,
                            occurred_at: event.occurred_at,
                            payload: ReadCursorPayload { user_id: event.user_id, sequence: event.sequence },
                        };
                        let Ok(text) = serde_json::to_string(&envelope) else {
                            close_socket(&mut outgoing, 1011, "event serialization failed").await;
                            break;
                        };
                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and sync missed delivery cursors").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = presence_events.recv() => {
                match event {
                    Ok(event) if event.user_id != user_id.as_uuid() => {
                        let target = UserId::from_uuid(event.user_id);
                        let visible = if event.online.is_some() {
                            state.auth.privacy(target).await.is_ok_and(|privacy| privacy.presence_visible)
                        } else { true };
                        if visible
                            && state.conversations.share_conversation(user_id, target).await.unwrap_or(false)
                            && !send_presence(&mut outgoing, &event).await
                        {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = community_events.recv() => {
                match event {
                    Ok(event) => {
                        let community_id = rustchat_domain::identity::CommunityId::from_uuid(event.community_id);
                        if state.communities.members(user_id, community_id).await.is_ok() {
                            let envelope = community_update_envelope(&event);
                            let Ok(text) = serde_json::to_string(&envelope) else {
                                close_socket(&mut outgoing, 1011, "event serialization failed").await;
                                break;
                            };
                            if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and reload community state").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            event = notification_events.recv() => {
                match event {
                    Ok(event) if event.recipient_id == user_id.as_uuid() => {
                        let Ok(text) = serde_json::to_string(&notification_envelope(&event)) else {
                            close_socket(&mut outgoing, 1011, "event serialization failed").await;
                            break;
                        };
                        if !send_frame(&mut outgoing, WsMessage::Text(text.into())).await { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        close_socket(&mut outgoing, 1013, "reconnect and refresh notifications").await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                if Instant::now().duration_since(last_pong_at) > HEARTBEAT_TIMEOUT {
                    close_socket(&mut outgoing, 1001, "heartbeat timeout").await;
                    break;
                }
                if !send_frame(&mut outgoing, WsMessage::Ping(Vec::new().into())).await { break; }
            }
            _ = resync_events.recv() => {
                // Events from other instances may have been missed: reconnect and resync.
                close_socket(&mut outgoing, 1013, "realtime events were interrupted").await;
                break;
            }
            _ = revalidate.tick() => {
                if state.auth.authenticate(&token).await.is_err() {
                    close_socket(&mut outgoing, 1008, "session expired or revoked").await;
                    break;
                }
                // Membership is rechecked periodically so removed members stop receiving events.
                let mut revoked = Vec::new();
                for id in subscriptions.iter().copied() {
                    if state.conversations.get(user_id, id).await.is_err() { revoked.push(id); }
                }
                for id in revoked {
                    subscriptions.remove(&id);
                    if !send_control(&mut outgoing, ControlReply { kind: "error", conversation_id: Some(id.as_uuid()), code: Some("NOT_FOUND") }).await { break; }
                }
            }
        }
    }
    if state.presence.disconnect(user_id.as_uuid()).await
        && state
            .auth
            .privacy(user_id)
            .await
            .is_ok_and(|privacy| privacy.presence_visible)
    {
        state.publish_presence(crate::PresenceEvent {
            user_id: user_id.as_uuid(),
            online: Some(false),
            occurred_at: time::OffsetDateTime::now_utc(),
        });
    }
}

pub(super) async fn send_control<S>(sink: &mut S, reply: ControlReply) -> bool
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    let Ok(text) = serde_json::to_string(&reply) else {
        return false;
    };
    send_frame(sink, WsMessage::Text(text.into())).await
}

pub(super) async fn send_presence<S>(sink: &mut S, event: &crate::PresenceEvent) -> bool
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    let Ok(text) = serde_json::to_string(&presence_envelope(event)) else {
        return false;
    };
    send_frame(sink, WsMessage::Text(text.into())).await
}

pub(super) async fn send_frame<S>(sink: &mut S, frame: WsMessage) -> bool
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    send_frame_with_timeout(sink, frame, Duration::from_secs(5)).await
}

pub(super) async fn send_frame_with_timeout<S>(
    sink: &mut S,
    frame: WsMessage,
    timeout: Duration,
) -> bool
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    matches!(
        tokio::time::timeout(timeout, sink.send(frame)).await,
        Ok(Ok(()))
    )
}

pub(super) async fn close_socket<S>(sink: &mut S, code: u16, reason: &'static str)
where
    S: futures_util::Sink<WsMessage> + Unpin,
{
    let _ = send_frame(
        sink,
        WsMessage::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })),
    )
    .await;
}
