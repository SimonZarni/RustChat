//! HTTP adapter: translates HTTP requests into application operations.

mod admin;
pub(crate) mod attachments;
mod auth;
mod client_ip;
pub mod cluster;
mod communities;
mod conversations;
mod error;
mod messages;
mod moderation;
mod notifications;
mod outgoing_webhooks;
mod presence;
mod realtime;
mod social;
mod voice;
mod webhooks;

use std::future::Future;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use uuid::Uuid;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post, put},
};
use futures_util::future::BoxFuture;
use rustchat_application::{auth::AuthService, error::AppError, messages::MessageService};
use rustchat_domain::{identity::UserId, message::Message};
use serde::Serialize;
use tokio::sync::broadcast;

pub use client_ip::ClientIpSource;
pub use error::ApiError;

/// Request bodies on the API are small JSON documents.
const MAX_BODY_BYTES: usize = 16 * 1024;

#[derive(Default)]
struct HttpMetrics {
    responses_by_class: [AtomicU64; 5],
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

type ReadinessProbe = Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;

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
    readiness_probe: ReadinessProbe,
    storage_probe: Option<ReadinessProbe>,
    metrics: Arc<HttpMetrics>,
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

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/admin/users", get(admin::list_users))
        .route("/admin/audit", get(admin::audit_log))
        .route(
            "/admin/users/{user_id}/suspension",
            axum::routing::put(admin::set_suspension),
        )
        .route(
            "/conversations",
            post(conversations::create).get(conversations::list),
        )
        .route("/friends", get(social::friends))
        .route("/search/messages", get(messages::search))
        .route("/threads", get(messages::thread_inbox))
        .route("/notifications", get(notifications::inbox))
        .route(
            "/notifications/push-config",
            get(notifications::push_config),
        )
        .route(
            "/notifications/push-subscriptions",
            post(notifications::save_push_subscription),
        )
        .route(
            "/notifications/push-subscriptions/{id}",
            delete(notifications::delete_push_subscription),
        )
        .route(
            "/notifications/dnd-schedule",
            get(notifications::dnd_schedule).put(notifications::set_dnd_schedule),
        )
        .route(
            "/communities/{community_id}/notification-preferences",
            get(notifications::community_preferences).put(notifications::set_community_preferences),
        )
        .route("/notifications/read-all", put(notifications::mark_all_read))
        .route(
            "/notifications/read-selected",
            put(notifications::mark_selected_read),
        )
        .route(
            "/notifications/{notification_id}/read",
            put(notifications::mark_read),
        )
        .route(
            "/friend-requests",
            get(social::requests).post(social::send_request),
        )
        .route(
            "/friend-requests/{request_id}/accept",
            post(social::accept_request),
        )
        .route(
            "/friend-requests/{request_id}/reject",
            post(social::reject_request),
        )
        .route(
            "/friend-requests/{request_id}",
            delete(social::cancel_request),
        )
        .route("/friends/{user_id}", delete(social::remove_friend))
        .route("/blocks", get(social::blocks).post(social::block))
        .route("/blocks/{user_id}", delete(social::unblock))
        .route("/conversations/{conversation_id}", get(conversations::get))
        .route(
            "/conversations/{conversation_id}/voice-calls",
            get(voice::call_history).post(voice::start_call),
        )
        .route("/voice-calls", get(voice::list_calls))
        .route(
            "/voice-calls/{call_id}",
            get(voice::call_progress).delete(voice::end_call),
        )
        .route("/voice-calls/{call_id}/response", post(voice::respond_call))
        .route(
            "/conversations/{conversation_id}/notification-preferences",
            get(conversations::notification_preferences)
                .put(conversations::set_notification_preferences),
        )
        .route(
            "/conversations/{conversation_id}/members",
            get(conversations::members).post(conversations::add_member),
        )
        .route(
            "/conversations/{conversation_id}/messages",
            post(messages::send).get(messages::list),
        )
        .route(
            "/conversations/{conversation_id}/pins",
            get(messages::pinned_messages),
        )
        .route(
            "/conversations/{conversation_id}/draft",
            get(messages::get_draft).put(messages::save_draft),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/pin",
            put(messages::pin).delete(messages::unpin),
        )
        .route(
            "/conversations/{conversation_id}/draft/attachments",
            get(attachments::draft_attachments),
        )
        .route(
            "/conversations/{conversation_id}/attachments",
            post(attachments::reserve),
        )
        .route(
            "/attachments/{attachment_id}/preview",
            get(attachments::preview),
        )
        .route(
            "/attachments/{attachment_id}/complete",
            post(attachments::complete),
        )
        .route("/attachments/{attachment_id}", delete(attachments::cancel))
        .route(
            "/attachments/{attachment_id}/download",
            get(attachments::download),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/attachments",
            get(attachments::list_for_message).post(attachments::link_to_message),
        )
        .route(
            "/conversations/{conversation_id}/files",
            get(messages::shared_files),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}",
            axum::routing::patch(messages::edit).delete(messages::delete),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/reactions",
            put(messages::add_reaction).delete(messages::remove_reaction),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/thread",
            get(messages::thread),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/thread/follow",
            put(messages::follow_thread),
        )
        .route(
            "/conversations/{conversation_id}/messages/{message_id}/thread/read",
            put(messages::read_thread),
        )
        .route(
            "/conversations/{conversation_id}/reactions",
            get(messages::list_reactions),
        )
        .route(
            "/conversations/{conversation_id}/read-cursor",
            put(messages::advance_read_cursor),
        )
        .route(
            "/conversations/{conversation_id}/read-cursor/rewind",
            post(messages::rewind_read_cursor),
        )
        .route(
            "/conversations/{conversation_id}/read-cursors",
            get(messages::read_cursors),
        )
        .route(
            "/conversations/{conversation_id}/delivery-cursor",
            put(messages::advance_delivery_cursor),
        )
        .route(
            "/conversations/{conversation_id}/delivery-cursors",
            get(messages::delivery_cursors),
        )
        .route("/realtime", get(realtime::upgrade))
        .route("/channels/{channel_id}/voice-token", post(voice::token))
        .route(
            "/conversations/{conversation_id}/voice-token",
            post(voice::conversation_token),
        )
        .route(
            "/communities",
            post(communities::create).get(communities::list),
        )
        .route(
            "/communities/{community_id}",
            patch(communities::update_settings).delete(communities::delete_community),
        )
        .route(
            "/communities/{community_id}/audit",
            get(communities::audit_log),
        )
        .route(
            "/communities/{community_id}/reports",
            post(communities::create_report).get(communities::list_reports),
        )
        .route(
            "/communities/{community_id}/outgoing-webhooks",
            post(outgoing_webhooks::create).get(outgoing_webhooks::list),
        )
        .route(
            "/communities/{community_id}/outgoing-webhooks/{webhook_id}",
            delete(outgoing_webhooks::delete).put(outgoing_webhooks::update),
        )
        .route(
            "/communities/{community_id}/outgoing-webhooks/{webhook_id}/deliveries",
            get(outgoing_webhooks::deliveries),
        )
        .route(
            "/communities/{community_id}/reports/bulk-resolve",
            post(communities::bulk_resolve_reports),
        )
        .route(
            "/communities/{community_id}/reports/{report_id}/resolve",
            post(communities::resolve_report),
        )
        .route(
            "/communities/{community_id}/ownership",
            post(communities::transfer_ownership),
        )
        .route("/communities/join", post(communities::join))
        .route(
            "/communities/{community_id}/members",
            get(communities::members).delete(communities::leave),
        )
        .route(
            "/communities/{community_id}/members/search",
            get(communities::search_members),
        )
        .route(
            "/communities/{community_id}/members/{user_id}",
            delete(communities::remove_member),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/moderation-history",
            get(moderation::history),
        )
        .route(
            "/communities/{community_id}/moderation/repeat-offenders",
            get(moderation::repeat_offenders),
        )
        .route(
            "/communities/{community_id}/escalation-settings",
            get(moderation::get_escalation_settings).put(moderation::set_escalation_settings),
        )
        .route(
            "/communities/{community_id}/moderation/suggestions",
            get(moderation::escalation_suggestions),
        )
        .route(
            "/communities/{community_id}/moderation/suggestions/{user_id}/dismiss",
            post(moderation::dismiss_escalation_suggestion),
        )
        .route(
            "/communities/{community_id}/moderation/members",
            get(moderation::search_members),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/notes",
            get(moderation::list_notes),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/notes/{note_id}",
            put(moderation::add_note).delete(moderation::delete_note),
        )
        .route(
            "/communities/{community_id}/bans",
            get(communities::list_bans),
        )
        .route(
            "/communities/{community_id}/timeouts",
            get(communities::list_timeouts),
        )
        .route(
            "/communities/{community_id}/timeouts/{user_id}",
            put(communities::set_timeout).delete(communities::clear_timeout),
        )
        .route(
            "/communities/{community_id}/bans/{user_id}",
            post(communities::ban_member).delete(communities::unban_member),
        )
        .route(
            "/communities/{community_id}/invites",
            get(communities::list_invites)
                .post(communities::create_invite)
                .delete(communities::revoke_invite),
        )
        .route(
            "/communities/{community_id}/invites/{invite_id}",
            delete(communities::revoke_invite_by_id),
        )
        .route(
            "/communities/{community_id}/channels",
            get(communities::channels).post(communities::create_channel),
        )
        .route(
            "/communities/{community_id}/categories",
            get(communities::categories).post(communities::create_category),
        )
        .route(
            "/communities/{community_id}/categories/{category_id}",
            patch(communities::update_category).delete(communities::delete_category),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}",
            patch(communities::update_channel).delete(communities::delete_channel),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/webhooks",
            get(webhooks::list).post(webhooks::create),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/webhooks/{webhook_id}",
            delete(webhooks::delete),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/webhooks/{webhook_id}/rotate",
            post(webhooks::rotate),
        )
        .route(
            "/communities/{community_id}/spam-settings",
            get(communities::get_spam_settings).put(communities::set_spam_settings),
        )
        .route(
            "/communities/{community_id}/join-controls",
            get(communities::get_join_controls).put(communities::set_join_controls),
        )
        .route(
            "/communities/{community_id}/channels/{channel_id}/slow-mode",
            get(communities::get_slow_mode).put(communities::set_slow_mode),
        )
        .route(
            "/communities/{community_id}/roles",
            get(communities::roles).post(communities::create_role),
        )
        .route(
            "/communities/{community_id}/roles/{role_id}",
            patch(communities::update_role).delete(communities::delete_role),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/roles",
            get(communities::member_role_ids),
        )
        .route(
            "/communities/{community_id}/members/{user_id}/roles/{role_id}",
            post(communities::assign_role).delete(communities::remove_role),
        )
        .route(
            "/channels/{channel_id}/permissions/{role_id}",
            get(communities::get_channel_override).put(communities::set_channel_override),
        )
        .route(
            "/conversations/{conversation_id}/members/{user_id}",
            delete(conversations::remove_member),
        )
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/login/mfa", post(auth::login_mfa))
        .route("/auth/mfa", get(auth::mfa_status))
        .route("/auth/mfa/totp", post(auth::begin_totp))
        .route("/auth/mfa/totp/confirm", post(auth::confirm_totp))
        .route("/auth/mfa/disable", post(auth::disable_mfa))
        .route(
            "/auth/mfa/recovery-codes",
            post(auth::regenerate_recovery_codes),
        )
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/email", get(auth::email_status).put(auth::set_email))
        .route("/auth/email/resend", post(auth::resend_email_verification))
        .route("/auth/email/verify", post(auth::verify_email))
        .route(
            "/auth/password-reset/request",
            post(auth::request_password_reset),
        )
        .route(
            "/auth/password-reset/complete",
            post(auth::complete_password_reset),
        )
        .route("/auth/deactivate", post(auth::deactivate_account))
        .route("/auth/delete", post(auth::delete_account))
        .route(
            "/auth/profile",
            get(auth::profile).patch(auth::update_profile),
        )
        .route(
            "/auth/privacy",
            get(auth::privacy).patch(auth::update_privacy),
        )
        .route("/auth/username", patch(auth::update_username))
        .route("/users/{username}/profile", get(auth::user_profile))
        .route("/auth/sessions", get(auth::list_sessions))
        .route("/auth/sessions/{session_id}", delete(auth::revoke_session))
        .fallback(|| async { ApiError::App(AppError::NotFound) })
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::apply_session_rotation,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_allowed_origin,
        ))
        .layer(middleware::map_response(no_store))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES));

    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .nest("/api/v1", api)
        // Server-to-server: authenticated by a signed body digest, not a
        // browser session, so it sits outside the cookie/Origin middleware.
        .route(
            "/webhooks/livekit",
            post(voice::livekit_webhook).layer(DefaultBodyLimit::max(voice::MAX_WEBHOOK_BYTES)),
        )
        // Incoming webhooks are called by other systems, not browsers: the
        // secret in the path is the credential, so there is no cookie or
        // `Origin` check, and the body has its own bound.
        .route(
            "/api/v1/webhooks/{webhook_id}/{secret}",
            post(webhooks::post).layer(DefaultBodyLimit::max(webhooks::MAX_POST_BYTES)),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            collect_http_metrics,
        ))
        .layer(middleware::map_response(security_headers))
        .with_state(state)
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
}

async fn healthz() -> Json<Health> {
    Json(Health { status: "ok" })
}

async fn readyz(State(state): State<AppState>) -> (StatusCode, Json<Health>) {
    let ready = (state.readiness_probe)().await;
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(Health {
            status: if ready { "ok" } else { "unavailable" },
        }),
    )
}

async fn collect_http_metrics(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let response = next.run(request).await;
    let status_class = (response.status().as_u16() as usize / 100).clamp(1, 5);
    state.metrics.responses_by_class[status_class - 1].fetch_add(1, Ordering::Relaxed);
    response
}

async fn metrics(State(state): State<AppState>) -> impl IntoResponse {
    let mut body = String::from(
        "# HELP rustchat_http_responses_total HTTP responses grouped by status class.\n# TYPE rustchat_http_responses_total counter\n",
    );
    for (index, class) in ["1xx", "2xx", "3xx", "4xx", "5xx"].into_iter().enumerate() {
        let value = state.metrics.responses_by_class[index].load(Ordering::Relaxed);
        body.push_str(&format!(
            "rustchat_http_responses_total{{status_class=\"{class}\"}} {value}\n"
        ));
    }
    let database_ready = u8::from((state.readiness_probe)().await);
    body.push_str(&format!("# HELP rustchat_database_ready Whether the database readiness probe succeeds.\n# TYPE rustchat_database_ready gauge\nrustchat_database_ready {database_ready}\n"));
    let storage_ready =
        measure_storage(&state.storage_probe, std::time::Duration::from_secs(3)).await;
    append_storage_metrics(&mut body, storage_ready);
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
}

async fn measure_storage(
    probe: &Option<ReadinessProbe>,
    deadline: std::time::Duration,
) -> Option<bool> {
    match probe {
        Some(probe) => Some(
            tokio::time::timeout(deadline, probe())
                .await
                .unwrap_or(false),
        ),
        None => None,
    }
}

fn append_storage_metrics(body: &mut String, ready: Option<bool>) {
    body.push_str("# HELP rustchat_storage_configured Whether attachment storage is configured.\n# TYPE rustchat_storage_configured gauge\n");
    body.push_str(&format!(
        "rustchat_storage_configured {}\n",
        u8::from(ready.is_some())
    ));
    if let Some(ready) = ready {
        body.push_str("# HELP rustchat_storage_ready Whether the authenticated bucket probe succeeds.\n# TYPE rustchat_storage_ready gauge\n");
        body.push_str(&format!("rustchat_storage_ready {}\n", u8::from(ready)));
    }
}

/// CSRF defence for cookie-authenticated, state-changing requests: browsers
/// always send `Origin` on cross-site POST/DELETE, and only configured
/// origins are accepted. Safe methods are not checked.
async fn require_allowed_origin(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return next.run(request).await;
    }
    let allowed = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| state.config.allowed_origins.iter().any(|a| a == origin));
    if allowed {
        next.run(request).await
    } else {
        ApiError::OriginNotAllowed.into_response()
    }
}

/// Authentication responses must never be cached.
async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers
        .entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert(HeaderValue::from_static("nosniff"));
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("no-referrer"));
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(
            "default-src 'none'; frame-ancestors 'none'",
        ));
    response
}

#[cfg(test)]
mod security_header_tests {
    use super::*;

    #[tokio::test]
    async fn handler_headers_are_preserved() {
        let mut response = StatusCode::OK.into_response();
        response.headers_mut().insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        );
        let response = security_headers(response).await;
        assert_eq!(response.headers()[header::REFERRER_POLICY], "same-origin");
    }

    #[test]
    fn storage_metrics_distinguish_disabled_healthy_and_unhealthy() {
        let mut text = String::new();
        append_storage_metrics(&mut text, None);
        assert!(text.contains("rustchat_storage_configured 0\n"));
        assert!(!text.contains("rustchat_storage_ready"));
        for (ready, value) in [(true, 1), (false, 0)] {
            let mut text = String::new();
            append_storage_metrics(&mut text, Some(ready));
            assert!(text.contains("rustchat_storage_configured 1\n"));
            assert!(text.contains(&format!("rustchat_storage_ready {value}\n")));
        }
    }

    #[tokio::test]
    async fn storage_probe_is_bounded_and_disabled_storage_is_absent() {
        assert_eq!(
            measure_storage(&None, std::time::Duration::from_millis(5)).await,
            None
        );
        let hanging: ReadinessProbe = Arc::new(|| Box::pin(std::future::pending()));
        assert_eq!(
            measure_storage(&Some(hanging), std::time::Duration::from_millis(5)).await,
            Some(false)
        );
    }
}
