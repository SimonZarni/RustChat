//! HTTP adapter: translates HTTP requests into application operations.

mod admin;
pub(crate) mod attachments;
mod auth;
mod client_ip;
pub mod cluster;
mod communities;
mod conversations;
mod error;
mod events;
mod layers;
mod messages;
mod moderation;
mod notifications;
mod ops;
mod outgoing_webhooks;
mod presence;
mod realtime;
mod routes;
mod social;
mod state;
mod voice;
mod webhooks;

pub use client_ip::ClientIpSource;
pub use error::ApiError;
pub use events::{
    CommunityEvent, DeliveryCursorEvent, NotificationEvent, PinEvent, PresenceEvent, ReactionEvent,
    ReadCursorEvent, TypingEvent,
};
pub use routes::router;
pub use state::{AppEvents, AppState, DEFAULT_VIDEO_LIMIT, HttpConfig, VoiceConfig};

/// Materialize missed invitations even if all clients are offline. The database
/// unique constraint makes concurrent workers on several instances safe.
pub fn spawn_missed_call_dispatcher(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let Some(service) = state.notifications.as_ref() else {
                continue;
            };
            match service.materialize_missed_calls().await {
                Ok(items) => {
                    for (call, user) in items {
                        state.publish_notification(NotificationEvent {
                            event_id: call,
                            recipient_id: user.as_uuid(),
                            kind: "missed_call".to_owned(),
                            occurred_at: time::OffsetDateTime::now_utc(),
                        });
                    }
                }
                Err(error) => tracing::warn!(%error, "could not create missed call notifications"),
            }
        }
    })
}

#[cfg(test)]
mod security_header_tests;
