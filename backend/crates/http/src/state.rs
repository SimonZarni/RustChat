//! Shared application state and HTTP configuration.

use std::future::Future;
use std::sync::{Arc, atomic::AtomicU64};

use crate::{ClientIpSource, cluster, presence};

use futures_util::future::BoxFuture;
use rustchat_application::{auth::AuthService, messages::MessageService};
use rustchat_domain::{identity::UserId, message::Message};
use tokio::sync::broadcast;

use crate::events::{
    CommunityEvent, DeliveryCursorEvent, NotificationEvent, PinEvent, PresenceEvent, ReactionEvent,
    ReadCursorEvent, TypingEvent,
};
/// Request bodies on the API are small JSON documents.
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024;

/// Camera and screen streams a voice room takes at once unless configured.
pub const DEFAULT_VIDEO_LIMIT: u32 = 8;

#[derive(Default)]
pub(crate) struct HttpMetrics {
    pub(crate) responses_by_class: [AtomicU64; 5],
}

#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// Exact `Origin` values (for example `https://chat.example.com`) allowed
    /// to make state-changing requests.
    pub allowed_origins: Vec<String>,
    /// Mark the session cookie `Secure`. Must be true behind HTTPS.
    pub cookie_secure: bool,
    pub session_ttl: time::Duration,
    /// How the client address used for rate limiting is determined.
    pub client_ip: ClientIpSource,
}

impl HttpConfig {
    /// With `Secure` the `__Host-` prefix makes browsers pin the cookie to
    /// this exact host and path. Without TLS (local development) it is
    /// rejected by browsers, so a plain name is used.
    pub fn cookie_name(&self) -> &'static str {
        if self.cookie_secure {
            "__Host-rustchat_session"
        } else {
            "rustchat_session"
        }
    }
}

pub(crate) type ReadinessProbe = Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub(crate) auth: Arc<AuthService>,
    pub(crate) api_limits: Option<Arc<rustchat_application::ratelimit::ApiRateLimiter>>,
    pub(crate) conversations: Arc<rustchat_application::conversations::ConversationService>,
    pub(crate) messages: Arc<MessageService>,
    pub(crate) attachments: Option<Arc<rustchat_application::attachments::AttachmentService>>,
    pub(crate) social: Option<Arc<rustchat_application::social::SocialService>>,
    pub(crate) notifications: Option<Arc<rustchat_application::notifications::NotificationService>>,
    pub(crate) outgoing_webhooks:
        Option<Arc<dyn rustchat_application::outgoing_webhooks::OutgoingWebhooks>>,
    pub(crate) voice: Option<VoiceConfig>,
    pub(crate) video_enabled: bool,
    pub(crate) video_limit: u32,
    pub(crate) voice_rooms: Option<Arc<dyn rustchat_application::ports::VoiceRooms>>,
    pub(crate) communities: Arc<rustchat_application::communities::CommunityService>,
    pub(crate) events: broadcast::Sender<Message>,
    pub(crate) typing_events: broadcast::Sender<TypingEvent>,
    pub(crate) read_cursor_events: broadcast::Sender<ReadCursorEvent>,
    pub(crate) reaction_events: broadcast::Sender<ReactionEvent>,
    pub(crate) pin_events: broadcast::Sender<PinEvent>,
    pub(crate) delivery_cursor_events: broadcast::Sender<DeliveryCursorEvent>,
    pub(crate) presence_events: broadcast::Sender<PresenceEvent>,
    pub(crate) community_events: broadcast::Sender<CommunityEvent>,
    pub(crate) notification_events: broadcast::Sender<NotificationEvent>,
    pub(crate) presence: Arc<presence::PresenceTracker>,
    /// Hands realtime events to the other server instances (a no-op when there is one).
    pub(crate) bus: Arc<dyn rustchat_application::ports::EventBus>,
    /// Signals every WebSocket to reconnect and resynchronize (events may have been missed).
    pub(crate) resync_events: broadcast::Sender<()>,
    pub(crate) config: Arc<HttpConfig>,
    pub(crate) readiness_probe: ReadinessProbe,
    pub(crate) storage_probe: Option<ReadinessProbe>,
    pub(crate) metrics: Arc<HttpMetrics>,
}

#[derive(Clone)]
pub struct AppEvents {
    pub messages: broadcast::Sender<Message>,
    pub typing: broadcast::Sender<TypingEvent>,
    pub read_cursors: broadcast::Sender<ReadCursorEvent>,
    pub reactions: broadcast::Sender<ReactionEvent>,
    pub pins: broadcast::Sender<PinEvent>,
    pub delivery_cursors: broadcast::Sender<DeliveryCursorEvent>,
    pub presence: broadcast::Sender<PresenceEvent>,
    pub community: broadcast::Sender<CommunityEvent>,
}

impl AppState {
    pub fn new(
        auth: Arc<AuthService>,
        conversations: Arc<rustchat_application::conversations::ConversationService>,
        messages: Arc<MessageService>,
        communities: Arc<rustchat_application::communities::CommunityService>,
        events: AppEvents,
        config: HttpConfig,
    ) -> Self {
        Self {
            auth,
            api_limits: None,
            conversations,
            messages,
            attachments: None,
            social: None,
            notifications: None,
            outgoing_webhooks: None,
            voice: None,
            video_enabled: false,
            video_limit: DEFAULT_VIDEO_LIMIT,
            voice_rooms: None,
            communities,
            events: events.messages,
            typing_events: events.typing,
            read_cursor_events: events.read_cursors,
            reaction_events: events.reactions,
            pin_events: events.pins,
            delivery_cursor_events: events.delivery_cursors,
            presence_events: events.presence,
            community_events: events.community,
            notification_events: broadcast::channel(512).0,
            presence: Arc::new(presence::PresenceTracker::default()),
            bus: Arc::new(rustchat_application::ports::NoEventBus),
            resync_events: broadcast::channel(16).0,
            config: Arc::new(config),
            readiness_probe: Arc::new(|| Box::pin(async { true })),
            storage_probe: None,
            metrics: Arc::new(HttpMetrics::default()),
        }
    }

    /// Run beside other instances: share realtime events through `bus`, count presence
    /// across instances with `presence`, and close sockets when `resync` fires.
    pub fn with_cluster(
        mut self,
        bus: Arc<dyn rustchat_application::ports::EventBus>,
        presence: Arc<dyn rustchat_application::ports::PresenceStore>,
        resync: broadcast::Sender<()>,
    ) -> Self {
        self.bus = bus;
        self.presence = Arc::new(presence::PresenceTracker::shared(presence));
        self.resync_events = resync;
        self
    }

    fn share<T: serde::Serialize>(&self, topic: &str, event: &T) {
        if let Ok(payload) = serde_json::to_value(event) {
            self.bus.publish(topic, payload);
        }
    }

    pub(crate) fn publish_message(&self, message: &Message) {
        let _ = self.events.send(message.clone());
        self.bus.publish(
            cluster::TOPIC_MESSAGE,
            serde_json::json!({ "id": message.id.as_uuid() }),
        );
    }

    pub(crate) fn publish_typing(&self, event: TypingEvent) {
        self.share(cluster::TOPIC_TYPING, &event);
        let _ = self.typing_events.send(event);
    }

    pub(crate) fn publish_read_cursor(&self, event: ReadCursorEvent) {
        self.share(cluster::TOPIC_READ_CURSOR, &event);
        let _ = self.read_cursor_events.send(event);
    }

    pub(crate) fn publish_delivery_cursor(&self, event: DeliveryCursorEvent) {
        self.share(cluster::TOPIC_DELIVERY_CURSOR, &event);
        let _ = self.delivery_cursor_events.send(event);
    }

    pub(crate) fn publish_reaction(&self, event: ReactionEvent) {
        self.share(cluster::TOPIC_REACTION, &event);
        let _ = self.reaction_events.send(event);
    }

    pub(crate) fn publish_pins(&self, event: PinEvent) {
        self.share(cluster::TOPIC_PINS, &event);
        let _ = self.pin_events.send(event);
    }

    pub(crate) fn publish_presence(&self, event: PresenceEvent) {
        self.share(cluster::TOPIC_PRESENCE, &event);
        let _ = self.presence_events.send(event);
    }

    pub(crate) fn publish_community(&self, event: CommunityEvent) {
        self.share(cluster::TOPIC_COMMUNITY, &event);
        let _ = self.community_events.send(event);
    }

    pub(crate) fn publish_notification(&self, event: NotificationEvent) {
        self.share(cluster::TOPIC_NOTIFICATION, &event);
        if let Some(notifications) = self.notifications.clone() {
            let user = UserId::from_uuid(event.recipient_id);
            let kind = event.kind.clone();
            let source = event.event_id;
            tokio::spawn(async move {
                if let Err(error) = notifications.dispatch_push(user, &kind, source).await {
                    tracing::warn!(%error, "could not dispatch web push notification");
                }
            });
        }
        let _ = self.notification_events.send(event);
    }

    /// A list refresh hint is not a notification and must never dispatch push.
    pub(crate) fn publish_conversation_activity(&self, event: NotificationEvent) {
        self.share(cluster::TOPIC_NOTIFICATION, &event);
        let _ = self.notification_events.send(event);
    }

    /// Enforce per-user and unauthenticated request budgets on authenticated routes.
    pub fn with_api_rate_limiter(
        mut self,
        limiter: Arc<rustchat_application::ratelimit::ApiRateLimiter>,
    ) -> Self {
        self.api_limits = Some(limiter);
        self
    }

    pub fn with_attachments(
        mut self,
        attachments: Arc<rustchat_application::attachments::AttachmentService>,
    ) -> Self {
        self.attachments = Some(attachments);
        self
    }

    pub fn with_social(mut self, social: Arc<rustchat_application::social::SocialService>) -> Self {
        self.social = Some(social);
        self
    }

    pub fn with_outgoing_webhooks(
        mut self,
        service: Arc<dyn rustchat_application::outgoing_webhooks::OutgoingWebhooks>,
    ) -> Self {
        self.outgoing_webhooks = Some(service);
        self
    }

    pub fn with_notifications(
        mut self,
        notifications: Arc<rustchat_application::notifications::NotificationService>,
    ) -> Self {
        self.notifications = Some(notifications);
        self
    }

    pub fn with_voice(mut self, voice: VoiceConfig) -> Self {
        self.voice = Some(voice);
        self
    }

    /// Allows camera and screen sharing in voice rooms. Audio only otherwise.
    pub fn with_video_enabled(mut self, enabled: bool) -> Self {
        self.video_enabled = enabled;
        self
    }

    /// Most camera and screen streams a voice room takes at once.
    pub fn with_video_limit(mut self, limit: u32) -> Self {
        self.video_limit = limit;
        self
    }

    /// Lets the server stop video in rooms that are already running.
    pub fn with_voice_rooms(
        mut self,
        rooms: Arc<dyn rustchat_application::ports::VoiceRooms>,
    ) -> Self {
        self.voice_rooms = Some(rooms);
        self
    }

    pub fn with_notification_events(
        mut self,
        events: broadcast::Sender<NotificationEvent>,
    ) -> Self {
        self.notification_events = events;
        self
    }

    pub fn with_readiness_probe<F, Fut>(mut self, probe: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = bool> + Send + 'static,
    {
        self.readiness_probe = Arc::new(move || Box::pin(probe()));
        self
    }

    pub fn with_storage_probe<F, Fut>(mut self, probe: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = bool> + Send + 'static,
    {
        self.storage_probe = Some(Arc::new(move || Box::pin(probe())));
        self
    }
}

#[derive(Clone)]
pub struct VoiceConfig {
    pub url: String,
    pub api_key: String,
    pub api_secret: String,
}

impl std::fmt::Debug for VoiceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceConfig")
            .field("url", &self.url)
            .field("api_key", &"<configured>")
            .field("api_secret", &"<redacted>")
            .finish()
    }
}
