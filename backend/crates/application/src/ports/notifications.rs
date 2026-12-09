//! Notifications, notification preferences and web push.

use async_trait::async_trait;
use rustchat_domain::identity::{ConversationId, UserId};
use time::OffsetDateTime;

use crate::error::AppError;

use super::{VoiceCallHistoryPage, VoiceCallInvitation, VoiceCallProgress, VoiceRoomEvent};

#[derive(Debug, Clone, serde::Serialize)]
pub struct NotificationRecord {
    pub id: uuid::Uuid,
    pub kind: String,
    pub actor_id: Option<uuid::Uuid>,
    pub actor_username: Option<String>,
    pub actor_webhook_name: Option<String>,
    pub conversation_id: Option<uuid::Uuid>,
    pub message_id: Option<uuid::Uuid>,
    /// For a thread reply, the root of its thread, so a client can open it.
    pub thread_root_id: Option<uuid::Uuid>,
    pub community_id: Option<uuid::Uuid>,
    pub event_type: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub read_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone)]
pub struct NotificationPageQuery {
    pub limit: usize,
    pub before: Option<(OffsetDateTime, uuid::Uuid)>,
    pub read: Option<bool>,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ConversationNotificationPreferences {
    pub conversation_id: uuid::Uuid,
    pub messages_enabled: bool,
    pub mentions_enabled: bool,
    pub muted: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub muted_until: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DndSchedule {
    pub enabled: bool,
    pub start_time: String,
    pub end_time: String,
    pub timezone: String,
    pub weekdays: Vec<i16>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CommunityNotificationPreferences {
    pub community_id: uuid::Uuid,
    pub member_events_enabled: bool,
    pub channel_events_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct WebPushSubscription {
    pub id: uuid::Uuid,
    pub endpoint: String,
    pub p256dh: String,
    pub auth_secret: String,
}

#[async_trait]
pub trait WebPushDelivery: Send + Sync {
    fn public_key(&self) -> String;
    async fn send(
        &self,
        subscription: &WebPushSubscription,
        payload: &str,
    ) -> Result<bool, AppError>;
}

#[async_trait]
pub trait NotificationRepository: Send + Sync {
    async fn voice_call_history(
        &self,
        user: UserId,
        conversation: ConversationId,
        before: Option<(OffsetDateTime, uuid::Uuid)>,
        limit: usize,
    ) -> Result<VoiceCallHistoryPage, AppError>;
    async fn record_voice_room_event(&self, event: VoiceRoomEvent) -> Result<(), AppError>;
    async fn materialize_missed_calls(&self) -> Result<Vec<(uuid::Uuid, UserId)>, AppError>;
    async fn create_voice_call(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<(uuid::Uuid, Vec<UserId>), AppError>;
    async fn list_voice_calls(&self, user: UserId) -> Result<Vec<VoiceCallInvitation>, AppError>;
    async fn voice_call_progress(
        &self,
        user: UserId,
        call: uuid::Uuid,
    ) -> Result<VoiceCallProgress, AppError>;
    async fn respond_voice_call(
        &self,
        user: UserId,
        call: uuid::Uuid,
        response: &str,
    ) -> Result<(ConversationId, UserId), AppError>;
    async fn end_voice_call(&self, user: UserId, call: uuid::Uuid)
    -> Result<Vec<UserId>, AppError>;
    async fn list(
        &self,
        user: UserId,
        query: NotificationPageQuery,
    ) -> Result<Vec<NotificationRecord>, AppError>;
    async fn unread_count(&self, user: UserId) -> Result<i64, AppError>;
    async fn mark_read(&self, user: UserId, notification: uuid::Uuid) -> Result<(), AppError>;
    async fn mark_all_read(&self, user: UserId) -> Result<(), AppError>;
    async fn mark_selected_read(&self, user: UserId, ids: &[uuid::Uuid]) -> Result<(), AppError>;
    async fn preferences(
        &self,
        user: UserId,
        conversation: ConversationId,
    ) -> Result<ConversationNotificationPreferences, AppError>;
    async fn set_preferences(
        &self,
        user: UserId,
        conversation: ConversationId,
        messages_enabled: bool,
        mentions_enabled: bool,
        muted: bool,
        muted_until: Option<OffsetDateTime>,
    ) -> Result<ConversationNotificationPreferences, AppError>;
    async fn dnd_schedule(&self, user: UserId) -> Result<DndSchedule, AppError>;
    async fn set_dnd_schedule(
        &self,
        user: UserId,
        schedule: DndSchedule,
    ) -> Result<DndSchedule, AppError>;
    async fn create_community_event(
        &self,
        community: rustchat_domain::identity::CommunityId,
        actor: UserId,
        event_type: &str,
        source: uuid::Uuid,
    ) -> Result<Vec<(UserId, uuid::Uuid)>, AppError>;
    async fn community_preferences(
        &self,
        user: UserId,
        community: rustchat_domain::identity::CommunityId,
    ) -> Result<CommunityNotificationPreferences, AppError>;
    async fn set_community_preferences(
        &self,
        user: UserId,
        community: rustchat_domain::identity::CommunityId,
        member_events_enabled: bool,
        channel_events_enabled: bool,
    ) -> Result<CommunityNotificationPreferences, AppError>;
    async fn save_push_subscription(
        &self,
        user: UserId,
        endpoint: &str,
        p256dh: &str,
        auth_secret: &str,
    ) -> Result<uuid::Uuid, AppError>;
    async fn delete_push_subscription(
        &self,
        user: UserId,
        subscription: uuid::Uuid,
    ) -> Result<(), AppError>;
    async fn push_subscriptions(&self, user: UserId) -> Result<Vec<WebPushSubscription>, AppError>;
    async fn is_in_dnd_schedule(&self, user: UserId) -> Result<bool, AppError>;
    async fn notification_exists(
        &self,
        user: UserId,
        kind: &str,
        source: uuid::Uuid,
    ) -> Result<bool, AppError>;
}
