//! The per-connection WebSocket loop.
//!
//! [`run_socket`] only waits for the next thing to happen. Each handler says whether the
//! connection carries on.

mod commands;
mod forward;
mod session;

use std::ops::ControlFlow;

use futures_util::stream::SplitSink;
use tokio::sync::broadcast::{self, error::RecvError};

use super::*;

/// `Break` ends the connection.
type Flow = ControlFlow<()>;

/// What one socket has to remember.
struct Connection {
    state: AppState,
    user_id: UserId,
    token: String,
    outgoing: SplitSink<WebSocket, WsMessage>,
    subscriptions: HashSet<ConversationId>,
    typing_sent_at: HashMap<ConversationId, Instant>,
    last_pong_at: Instant,
}

/// This socket's subscriptions to the server's event channels. Kept apart from
/// [`Connection`] so that waiting on them does not borrow it.
struct Feeds {
    messages: broadcast::Receiver<DomainMessage>,
    typing: broadcast::Receiver<crate::TypingEvent>,
    read_cursors: broadcast::Receiver<crate::ReadCursorEvent>,
    reactions: broadcast::Receiver<crate::ReactionEvent>,
    pins: broadcast::Receiver<crate::PinEvent>,
    delivery_cursors: broadcast::Receiver<crate::DeliveryCursorEvent>,
    presence: broadcast::Receiver<crate::PresenceEvent>,
    community: broadcast::Receiver<crate::CommunityEvent>,
    notifications: broadcast::Receiver<crate::NotificationEvent>,
    resync: broadcast::Receiver<()>,
}

impl Feeds {
    fn subscribe(state: &AppState) -> Self {
        Self {
            messages: state.events.subscribe(),
            typing: state.typing_events.subscribe(),
            read_cursors: state.read_cursor_events.subscribe(),
            reactions: state.reaction_events.subscribe(),
            pins: state.pin_events.subscribe(),
            delivery_cursors: state.delivery_cursor_events.subscribe(),
            presence: state.presence_events.subscribe(),
            community: state.community_events.subscribe(),
            notifications: state.notification_events.subscribe(),
            resync: state.resync_events.subscribe(),
        }
    }
}

fn delayed_interval(every: Duration) -> tokio::time::Interval {
    let mut interval = tokio::time::interval(every);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    interval
}

pub(super) async fn run_socket(socket: WebSocket, state: AppState, user_id: UserId, token: String) {
    let (outgoing, mut incoming) = socket.split();
    let mut feeds = Feeds::subscribe(&state);
    let mut connection = Connection {
        state,
        user_id,
        token,
        outgoing,
        subscriptions: HashSet::new(),
        typing_sent_at: HashMap::new(),
        last_pong_at: Instant::now(),
    };
    connection.announce_arrival().await;
    let mut heartbeat = delayed_interval(HEARTBEAT_EVERY);
    connection.last_pong_at = Instant::now();
    heartbeat.tick().await;
    let mut revalidate = delayed_interval(SESSION_REVALIDATE_EVERY);
    revalidate.tick().await;

    loop {
        let flow = tokio::select! {
            frame = incoming.next() => connection.on_frame(frame).await,
            event = feeds.messages.recv() => connection.on_message(event).await,
            event = feeds.typing.recv() => connection.on_typing(event).await,
            event = feeds.read_cursors.recv() => connection.on_read_cursor(event).await,
            event = feeds.pins.recv() => connection.on_pins(event).await,
            event = feeds.reactions.recv() => connection.on_reaction(event).await,
            event = feeds.delivery_cursors.recv() => connection.on_delivery_cursor(event).await,
            event = feeds.presence.recv() => connection.on_presence(event).await,
            event = feeds.community.recv() => connection.on_community(event).await,
            event = feeds.notifications.recv() => connection.on_notification(event).await,
            _ = heartbeat.tick() => connection.on_heartbeat().await,
            // Events from other instances may have been missed: reconnect and resync.
            _ = feeds.resync.recv() => connection.close(1013, "realtime events were interrupted").await,
            _ = revalidate.tick() => connection.on_revalidate().await,
        };
        if flow.is_break() {
            break;
        }
    }
    connection.announce_departure().await;
}

fn continue_if(delivered: bool) -> Flow {
    if delivered {
        Flow::Continue(())
    } else {
        Flow::Break(())
    }
}

impl Connection {
    async fn send(&mut self, frame: WsMessage) -> Flow {
        continue_if(send_frame(&mut self.outgoing, frame).await)
    }

    async fn reply(&mut self, reply: ControlReply) -> Flow {
        continue_if(send_control(&mut self.outgoing, reply).await)
    }

    async fn refuse(&mut self, conversation: Option<ConversationId>, code: &'static str) -> Flow {
        self.reply(ControlReply {
            kind: "error",
            conversation_id: conversation.map(|id| id.as_uuid()),
            code: Some(code),
        })
        .await
    }

    async fn acknowledge(&mut self, kind: &'static str, conversation: ConversationId) -> Flow {
        self.reply(ControlReply {
            kind,
            conversation_id: Some(conversation.as_uuid()),
            code: None,
        })
        .await
    }

    async fn close(&mut self, code: u16, reason: &'static str) -> Flow {
        close_socket(&mut self.outgoing, code, reason).await;
        Flow::Break(())
    }

    /// Sends an event envelope, closing the socket if it cannot be encoded.
    async fn emit(&mut self, envelope: &impl Serialize) -> Flow {
        match serde_json::to_string(envelope) {
            Ok(text) => self.send(WsMessage::Text(text.into())).await,
            Err(_) => self.close(1011, "event serialization failed").await,
        }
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
