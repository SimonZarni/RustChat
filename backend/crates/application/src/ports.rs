//! Ports: capabilities the application needs from the outside world.
//! Infrastructure implements them; the application never names a concrete
//! database, hashing library or clock.

use async_trait::async_trait;
use rustchat_domain::{
    attachment::Attachment,
    community::{Category, Channel, ChannelType, Community, Role},
    conversation::{Conversation, ConversationKind, ConversationName},
    identity::{
        AttachmentId, CategoryId, ChannelId, CommunityId, ConversationId, EmailAddress, MessageId,
        PlainPassword, ProfilePrivacy, RoleId, Session, SessionId, User, UserId, UserProfile,
        Username, WebhookId,
    },
    message::{
        DeliveryCursor, Message, MessageContent, MessagePage, MessageReaction, ReactionEmoji,
        ReactionMutation, ReadCursor,
    },
};
use time::OffsetDateTime;

use crate::error::AppError;

/// SHA-256 digest of a session token. Only digests are persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenDigest(pub [u8; 32]);

/// An incoming webhook as managers see it. The secret is never part of it.
#[derive(Debug, Clone)]
pub struct Webhook {
    pub id: WebhookId,
    pub community_id: CommunityId,
    pub channel_id: ChannelId,
    pub name: String,
    pub created_by: Option<UserId>,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
}

/// A freshly generated secret session token and its digest.
pub struct NewToken {
    pub raw: String,
    pub digest: TokenDigest,
}

pub struct NewUser {
    pub id: UserId,
    pub username: Username,
    pub email: Option<EmailAddress>,
    pub password_hash: String,
    pub created_at: OffsetDateTime,
}

pub struct UserCredentials {
    pub user: User,
    pub password_hash: String,
}

pub struct NewSession {
    pub session: Session,
    pub token_digest: TokenDigest,
}

/// A session joined with its owner, as found by token digest.
pub struct ActiveSession {
    pub session: Session,
    pub user: User,
    /// Last recorded activity; used for the idle timeout.
    pub last_seen_at: OffsetDateTime,
    /// When the cookie token was last replaced; used to schedule rotation.
    pub token_rotated_at: OffsetDateTime,
    /// The request presented the previous token during its rotation grace period.
    pub via_previous_token: bool,
}

/// A TOTP secret sealed with the server key. Only the ciphertext and nonce are stored.
#[derive(Clone, PartialEq, Eq)]
pub struct EncryptedSecret {
    pub ciphertext: Vec<u8>,
    pub nonce: [u8; 12],
}

impl std::fmt::Debug for EncryptedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EncryptedSecret(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpRecord {
    pub secret: EncryptedSecret,
    /// False while enrolment is pending a first valid code.
    pub confirmed: bool,
    pub last_used_step: Option<i64>,
}

/// TOTP (RFC 6238) and the sealing of its secrets. Implemented with
/// maintained, reviewed libraries; no cryptography lives in this crate.
pub trait TotpEngine: Send + Sync {
    /// A new random secret of at least 160 bits.
    fn generate_secret(&self) -> Result<Vec<u8>, AppError>;
    /// Encrypt a secret so that it can only be opened for `user_id`.
    fn seal(&self, user_id: UserId, secret: &[u8]) -> Result<EncryptedSecret, AppError>;
    fn open(&self, user_id: UserId, sealed: &EncryptedSecret) -> Result<Vec<u8>, AppError>;
    fn base32(&self, secret: &[u8]) -> String;
    /// An `otpauth://` URI for authenticator apps.
    fn provisioning_uri(&self, secret: &[u8], account: &str) -> Result<String, AppError>;
    /// The time step a six-digit `code` matches at `now` (allowing one step of
    /// clock skew either way), in constant time with respect to the code.
    fn matching_step(&self, secret: &[u8], code: &str, now: OffsetDateTime) -> Option<i64>;
}

#[async_trait]
pub trait MfaRepository: Send + Sync {
    async fn totp(&self, user_id: UserId) -> Result<Option<TotpRecord>, AppError>;
    /// Store a new pending secret, replacing an earlier pending one. Returns
    /// false when the user already has a confirmed secret.
    async fn begin_totp(
        &self,
        user_id: UserId,
        secret: &EncryptedSecret,
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Confirm a pending secret, recording the accepted step and replacing the
    /// recovery codes, atomically. Returns false when nothing was pending.
    async fn confirm_totp(
        &self,
        user_id: UserId,
        step: i64,
        recovery_digests: &[TokenDigest],
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Accept `step` only if it is newer than every step accepted before.
    async fn use_totp_step(&self, user_id: UserId, step: i64) -> Result<bool, AppError>;
    async fn use_recovery_code(
        &self,
        user_id: UserId,
        digest: &TokenDigest,
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    async fn recovery_codes_remaining(&self, user_id: UserId) -> Result<u32, AppError>;
    async fn replace_recovery_codes(
        &self,
        user_id: UserId,
        digests: &[TokenDigest],
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    /// Remove the secret, recovery codes and pending challenges.
    async fn disable_totp(&self, user_id: UserId) -> Result<(), AppError>;
    async fn create_challenge(
        &self,
        user_id: UserId,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError>;
    /// Spend one attempt on a live challenge and return its (still active) user.
    /// None when unknown, expired, out of attempts or the user is not active.
    async fn attempt_challenge(
        &self,
        digest: &TokenDigest,
        now: OffsetDateTime,
        max_attempts: i32,
    ) -> Result<Option<User>, AppError>;
    async fn delete_challenge(&self, digest: &TokenDigest) -> Result<(), AppError>;
}

/// A user as named in an audit entry. The username is as currently stored, so a
/// deleted account appears under its tombstone name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditUser {
    pub id: UserId,
    pub username: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEvent {
    pub id: rustchat_domain::identity::AuditEventId,
    pub event_type: String,
    pub actor: Option<AuditUser>,
    /// The account acted upon (instance audit only).
    pub target: Option<AuditUser>,
    pub details: serde_json::Value,
    pub created_at: OffsetDateTime,
}

/// One newest-first page of audit events; `next_cursor` is the id to pass as
/// `before` to continue, present only when more events exist.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditPage {
    pub events: Vec<AuditEvent>,
    pub next_cursor: Option<rustchat_domain::identity::AuditEventId>,
}

/// The recovery email address of an account and whether its owner confirmed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailStatus {
    pub address: Option<EmailAddress>,
    pub verified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyEmailOutcome {
    Verified,
    /// Unknown, used, expired, or issued for an address the account no longer has.
    Invalid,
    /// Another account has already verified this address.
    AddressInUse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminUser {
    pub user: User,
    pub is_instance_admin: bool,
    pub deactivated_at: Option<OffsetDateTime>,
    pub suspended_at: Option<OffsetDateTime>,
    pub deleted_at: Option<OffsetDateTime>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CreateUserOutcome {
    Created,
    UsernameTaken,
    EmailTaken,
}

#[async_trait]
pub trait UserRepository: Send + Sync {
    async fn create(&self, user: NewUser) -> Result<CreateUserOutcome, AppError>;
    async fn find_credentials(
        &self,
        username: &Username,
    ) -> Result<Option<UserCredentials>, AppError>;
    async fn find_discoverable(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<User>, AppError>;
    async fn find_profile_for_caller(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<UserProfile>, AppError>;
    async fn update_username(&self, user_id: UserId, username: &Username)
    -> Result<User, AppError>;
    async fn get_profile(&self, user_id: UserId) -> Result<UserProfile, AppError>;
    async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
        now: OffsetDateTime,
    ) -> Result<UserProfile, AppError>;
    async fn get_privacy(&self, user_id: UserId) -> Result<ProfilePrivacy, AppError>;
    async fn update_privacy(
        &self,
        user_id: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError>;
    async fn deactivate_account(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn delete_account(
        &self,
        user_id: UserId,
        tombstone_username: &Username,
        unusable_password_hash: &str,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn email_status(&self, user_id: UserId) -> Result<EmailStatus, AppError>;
    /// Set or clear the address. A new address is unverified, and verification
    /// tokens issued for the previous one are discarded.
    async fn set_email(
        &self,
        user_id: UserId,
        email: Option<&EmailAddress>,
    ) -> Result<(), AppError>;
    /// Store a verification token for the account's current address, replacing
    /// earlier ones. Returns false when the account no longer has `email`.
    async fn issue_email_verification_token(
        &self,
        user_id: UserId,
        email: &EmailAddress,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Consume a verification token and mark its address verified.
    async fn verify_email_with_token(
        &self,
        digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<VerifyEmailOutcome, AppError>;
    async fn issue_password_reset_token(
        &self,
        email: &EmailAddress,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError>;
    async fn reset_password_with_token(
        &self,
        digest: TokenDigest,
        password_hash: String,
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    async fn list_admin_users(&self, limit: i64) -> Result<Vec<AdminUser>, AppError>;
    /// Instance administration audit events, newest first.
    async fn list_admin_audit(
        &self,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError>;
    async fn set_user_suspended(
        &self,
        actor: UserId,
        target: UserId,
        suspended: bool,
        now: OffsetDateTime,
    ) -> Result<AdminUser, AppError>;
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SocialUser {
    pub id: uuid::Uuid,
    pub username: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FriendRequest {
    pub id: uuid::Uuid,
    pub user: SocialUser,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[async_trait]
pub trait SocialRepository: Send + Sync {
    async fn requests(&self, user: UserId, incoming: bool) -> Result<Vec<FriendRequest>, AppError>;
    async fn friends(&self, user: UserId) -> Result<Vec<SocialUser>, AppError>;
    async fn blocks(&self, user: UserId) -> Result<Vec<SocialUser>, AppError>;
    async fn send_request(
        &self,
        sender: UserId,
        username: &Username,
    ) -> Result<(uuid::Uuid, UserId), AppError>;
    async fn accept_request(&self, user: UserId, request: uuid::Uuid) -> Result<(), AppError>;
    async fn reject_request(&self, user: UserId, request: uuid::Uuid) -> Result<(), AppError>;
    async fn cancel_request(&self, user: UserId, request: uuid::Uuid) -> Result<(), AppError>;
    async fn remove_friend(&self, user: UserId, friend: UserId) -> Result<(), AppError>;
    async fn block(&self, user: UserId, username: &Username) -> Result<(), AppError>;
    async fn unblock(&self, user: UserId, blocked: UserId) -> Result<(), AppError>;
}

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
pub struct VoiceCallInvitation {
    pub id: uuid::Uuid,
    pub conversation_id: uuid::Uuid,
    pub caller_id: uuid::Uuid,
    pub caller_username: String,
    pub response: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallProgress {
    pub pending: i64,
    pub accepted: i64,
    pub declined: i64,
    pub expired: bool,
    pub ended: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallParticipant {
    pub user_id: uuid::Uuid,
    pub username: String,
}

/// Who answered a call. Counts and names cover only recipients the viewer may
/// see: current conversation members with no block in either direction.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallOutcome {
    pub recipients: i64,
    pub accepted: Vec<VoiceCallParticipant>,
    pub declined: i64,
    pub no_answer: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallHistory {
    pub id: uuid::Uuid,
    pub caller_id: uuid::Uuid,
    pub caller_username: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When a second eligible participant joined the audio room.
    #[serde(with = "time::serde::rfc3339::option")]
    pub connected_at: Option<OffsetDateTime>,
    /// Seconds from `connected_at` until the last participant left. Absent
    /// until the audio session is known to have ended.
    pub duration_secs: Option<i64>,
    pub outcome: VoiceCallOutcome,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoiceCallHistoryPage {
    pub calls: Vec<VoiceCallHistory>,
    pub next_cursor: Option<String>,
}

/// A trusted event from the voice server about a conversation's audio room.
#[derive(Debug, Clone)]
pub enum VoiceRoomEvent {
    ParticipantJoined {
        conversation: ConversationId,
        user: UserId,
        at: OffsetDateTime,
    },
    ParticipantLeft {
        conversation: ConversationId,
        user: UserId,
        at: OffsetDateTime,
    },
    RoomFinished {
        conversation: ConversationId,
        at: OffsetDateTime,
    },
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

/// Keyset position in the conversation list, ordered by most recent activity.
/// It carries the sort key itself, so a conversation that moves while a client
/// pages cannot shift the boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversationCursor {
    pub activity_at: OffsetDateTime,
    pub id: ConversationId,
}

impl ConversationCursor {
    /// `<activity unix microseconds>_<conversation id>`.
    pub fn encode(&self) -> String {
        format!(
            "{}_{}",
            self.activity_at.unix_timestamp_nanos() / 1_000,
            self.id.as_uuid()
        )
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let micros: i128 = micros.parse().ok()?;
        Some(Self {
            activity_at: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?)
                .ok()?,
            id: ConversationId::from_uuid(uuid::Uuid::parse_str(id).ok()?),
        })
    }
}

/// Newest message the viewer may see in a conversation. Deleted messages and
/// messages from senders the viewer has a block relationship with are skipped.
#[derive(Debug, Clone)]
pub struct LastMessagePreview {
    pub sender_id: UserId,
    pub sender_username: String,
    pub sequence: i64,
    pub created_at: OffsetDateTime,
    /// Whitespace-collapsed and truncated; `None` for attachment-only messages.
    pub text: Option<String>,
    pub has_attachments: bool,
}

#[derive(Debug, Clone)]
pub struct ConversationSummary {
    pub conversation: Conversation,
    /// Time of the newest message, or the creation time while it is empty.
    pub last_activity_at: OffsetDateTime,
    pub last_message: Option<LastMessagePreview>,
    /// Messages from other members after the viewer's read cursor, excluding
    /// deleted messages and blocked senders. Capped at [`MAX_UNREAD_COUNT`].
    pub unread_count: i64,
}

pub const MAX_UNREAD_COUNT: i64 = 100;

#[derive(Debug, Clone)]
pub struct ConversationSummaryPage {
    pub items: Vec<ConversationSummary>,
    pub next_cursor: Option<ConversationCursor>,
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

#[async_trait]
pub trait ConversationRepository: Send + Sync {
    async fn private_activity_members(
        &self,
        caller: UserId,
        conversation: ConversationId,
        group_only: bool,
    ) -> Result<Vec<UserId>, AppError>;
    async fn create_or_get_direct(
        &self,
        caller: UserId,
        target: UserId,
    ) -> Result<Conversation, AppError>;
    async fn create_group(
        &self,
        creator: UserId,
        name: Option<ConversationName>,
        members: Vec<UserId>,
        max_members: usize,
    ) -> Result<Conversation, AppError>;
    async fn add_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
        max_members: usize,
    ) -> Result<(), AppError>;
    async fn remove_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn list_for_member(
        &self,
        caller: UserId,
        before: Option<ConversationCursor>,
        limit: usize,
    ) -> Result<ConversationSummaryPage, AppError>;
    async fn find_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Conversation, AppError>;
    async fn members_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<User>, AppError>;
    async fn members_presence_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<(User, bool)>, AppError>;
    async fn share_conversation(&self, first: UserId, second: UserId) -> Result<bool, AppError>;
}

/// Longest search text accepted, in characters.
pub const MAX_SEARCH_TEXT_CHARS: usize = 100;
/// Shortest search text accepted, in characters (after trimming).
pub const MIN_SEARCH_TEXT_CHARS: usize = 2;

/// Keyset position in search results, newest first. Carries the sort key itself,
/// so messages sent while a client pages cannot shift the boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageSearchCursor {
    pub created_at: OffsetDateTime,
    pub message: MessageId,
}

impl MessageSearchCursor {
    /// `<created_at unix microseconds>_<message id>`.
    pub fn encode(&self) -> String {
        format!(
            "{}_{}",
            self.created_at.unix_timestamp_nanos() / 1_000,
            self.message.as_uuid()
        )
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let micros: i128 = micros.parse().ok()?;
        Some(Self {
            created_at: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?)
                .ok()?,
            message: MessageId::from_uuid(uuid::Uuid::parse_str(id).ok()?),
        })
    }
}

#[derive(Debug, Clone)]
pub struct MessageSearchQuery {
    /// Trimmed text to find, matched case-insensitively anywhere in a message.
    pub text: String,
    pub conversation: Option<ConversationId>,
    pub thread_filter: Option<bool>,
    pub thread_root: Option<MessageId>,
    /// Only messages from this username (case-insensitive).
    pub sender_username: Option<String>,
    pub since: Option<OffsetDateTime>,
    pub until: Option<OffsetDateTime>,
    pub before: Option<MessageSearchCursor>,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct SearchChannelInfo {
    pub channel_id: uuid::Uuid,
    pub channel_name: String,
    pub community_id: uuid::Uuid,
    pub community_name: String,
}

#[derive(Debug, Clone)]
pub struct MessageSearchHit {
    pub message_id: MessageId,
    pub conversation_id: ConversationId,
    pub conversation_kind: ConversationKind,
    /// Group name, when the conversation is a named group.
    pub conversation_name: Option<String>,
    /// Set when the message was sent in a community channel.
    pub channel: Option<SearchChannelInfo>,
    pub sequence: i64,
    /// The root of the thread this message replies in, so a client can open it.
    pub thread_root_id: Option<MessageId>,
    /// `None` for a webhook post, whose name is then `sender_username`.
    pub sender_id: Option<UserId>,
    pub sender_username: String,
    pub created_at: OffsetDateTime,
    pub edited_at: Option<OffsetDateTime>,
    /// The message text around the first match, whitespace-collapsed.
    pub snippet: String,
}

#[derive(Debug, Clone)]
pub struct MessageSearchPage {
    pub hits: Vec<MessageSearchHit>,
    pub next_cursor: Option<MessageSearchCursor>,
}

#[derive(Debug, Clone, Copy)]
pub struct ThreadInboxCursor {
    pub unread: bool,
    pub activity: OffsetDateTime,
    pub root: MessageId,
}
impl ThreadInboxCursor {
    pub fn encode(self) -> String {
        format!(
            "{}_{}_{}",
            u8::from(self.unread),
            self.activity.unix_timestamp_nanos() / 1_000,
            self.root.as_uuid()
        )
    }
    pub fn decode(raw: &str) -> Option<Self> {
        let mut parts = raw.split('_');
        let unread = match parts.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let micros: i128 = parts.next()?.parse().ok()?;
        let root = MessageId::from_uuid(uuid::Uuid::parse_str(parts.next()?).ok()?);
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            unread,
            activity: OffsetDateTime::from_unix_timestamp_nanos(micros.checked_mul(1_000)?).ok()?,
            root,
        })
    }
}
#[derive(Debug)]
pub struct ThreadInboxItem {
    pub root: MessageId,
    pub conversation: ConversationId,
    pub community_id: Option<uuid::Uuid>,
    pub conversation_name: String,
    pub preview: String,
    pub activity: OffsetDateTime,
    pub unread_count: i64,
}
pub struct ThreadInboxPage {
    pub items: Vec<ThreadInboxItem>,
    pub next_cursor: Option<ThreadInboxCursor>,
}

pub struct ThreadMessageRequest {
    pub caller: UserId,
    pub conversation: ConversationId,
    pub client_message_id: MessageId,
    pub reply_to_message_id: Option<MessageId>,
    pub thread_root_id: Option<MessageId>,
    pub also_in_channel: bool,
    pub content: MessageContent,
    pub attachments: Vec<AttachmentId>,
    pub draft_clear: Option<DraftClear>,
}

#[derive(Debug, Clone)]
pub struct DraftClear {
    pub revision: i64,
    pub content: String,
}

pub struct ThreadPage {
    pub following: bool,
    pub root: Message,
    pub replies: MessagePage,
    pub read_sequence: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct MessageDraft {
    pub content: String,
    pub revision: i64,
    pub reply_to_message_id: Option<MessageId>,
    pub reply_to_preview: Option<String>,
    pub operation_id: uuid::Uuid,
}

pub struct SharedFile {
    pub attachment: Attachment,
    pub message_sequence: i64,
    pub thread_root_id: Option<MessageId>,
}

pub struct SharedFilesPage {
    pub files: Vec<SharedFile>,
    pub next_before: Option<(i64, uuid::Uuid)>,
    pub used_bytes: i64,
}

#[async_trait]
pub trait MessageRepository: Send + Sync {
    async fn shared_files(
        &self,
        caller: UserId,
        conversation: ConversationId,
        category: &str,
        before: Option<(i64, uuid::Uuid)>,
        limit: usize,
    ) -> Result<SharedFilesPage, AppError>;
    async fn get_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
    ) -> Result<Option<MessageDraft>, AppError>;
    #[allow(clippy::too_many_arguments)] // One revision-checked write, including its quote target.
    async fn save_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
        content: String,
        reply_to_message_id: Option<MessageId>,
        revision: i64,
        operation: uuid::Uuid,
    ) -> Result<MessageDraft, AppError>;
    async fn pinned_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<Message>, AppError>;
    async fn set_message_pinned(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        pinned: bool,
    ) -> Result<bool, AppError>;
    async fn thread_inbox(
        &self,
        caller: UserId,
        before: Option<ThreadInboxCursor>,
        limit: usize,
    ) -> Result<ThreadInboxPage, AppError>;
    async fn thread_notification_recipients(
        &self,
        message: MessageId,
    ) -> Result<Vec<UserId>, AppError>;
    async fn thread_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        before_sequence: Option<i64>,
        limit: usize,
    ) -> Result<ThreadPage, AppError>;
    async fn set_thread_following(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        following: bool,
    ) -> Result<(), AppError>;
    async fn mark_thread_read(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        sequence: i64,
    ) -> Result<i64, AppError>;
    /// Replies the caller has not read in each thread they follow, among the
    /// given roots. Threads the caller does not follow are omitted.
    async fn thread_unread_counts(
        &self,
        caller: UserId,
        conversation: ConversationId,
        roots: &[MessageId],
    ) -> Result<Vec<(MessageId, i64)>, AppError>;
    async fn send_thread_message(&self, request: ThreadMessageRequest)
    -> Result<Message, AppError>;
    /// Messages the caller may read that contain the query text, newest first.
    async fn search(
        &self,
        caller: UserId,
        query: MessageSearchQuery,
    ) -> Result<MessageSearchPage, AppError>;
    async fn send(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
    ) -> Result<Message, AppError>;
    async fn send_with_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
        attachments: Vec<AttachmentId>,
    ) -> Result<Message, AppError> {
        if !attachments.is_empty() {
            return Err(AppError::InvalidAttachmentRequest);
        }
        self.send(
            caller,
            conversation,
            client_message_id,
            reply_to_message_id,
            content,
        )
        .await
    }
    async fn edit(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        content: MessageContent,
    ) -> Result<Message, AppError>;
    async fn delete(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
    ) -> Result<Message, AppError>;
    async fn list_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        before_sequence: Option<i64>,
        after_sequence: Option<i64>,
        limit: usize,
    ) -> Result<MessagePage, AppError>;
    async fn advance_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError>;
    /// Moves the caller's read position back to `sequence` ("mark as unread"). It
    /// never moves the position forward; a value at or above the current one
    /// leaves it unchanged.
    async fn rewind_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError>;
    async fn read_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<ReadCursor>, AppError>;
    async fn list_reactions(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<MessageReaction>, AppError>;
    async fn set_reaction(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        emoji: ReactionEmoji,
        added: bool,
        now: OffsetDateTime,
    ) -> Result<ReactionMutation, AppError>;
    async fn advance_delivery_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<DeliveryCursor, AppError>;
    async fn delivery_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<DeliveryCursor>, AppError>;
}

/// Where an unsent message is being written: a conversation, or one of its threads.
#[derive(Debug, Clone, Copy)]
pub struct DraftSlot {
    pub thread_root: Option<MessageId>,
}

#[async_trait]
pub trait AttachmentRepository: Send + Sync {
    #[allow(clippy::too_many_arguments)] // One atomic reservation: authorization, quota and insert.
    async fn reserve(
        &self,
        caller: UserId,
        conversation: ConversationId,
        id: AttachmentId,
        storage_key: &str,
        file_name: &str,
        declared_type: &str,
        byte_size: i64,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
        quota_bytes: i64,
        draft: Option<DraftSlot>,
    ) -> Result<(String, String), AppError>;
    /// The caller's own finished, unsent files for one composer, oldest first.
    async fn draft_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        slot: DraftSlot,
        now: OffsetDateTime,
    ) -> Result<Vec<Attachment>, AppError>;
    async fn complete(
        &self,
        caller: UserId,
        attachment: AttachmentId,
        media_type: &str,
        actual_size: i64,
        now: OffsetDateTime,
        keep_until: OffsetDateTime,
    ) -> Result<Attachment, AppError>;
    async fn pending_upload(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String, i64), AppError>;
    async fn for_download(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(Attachment, String), AppError>;
    async fn attach_to_message(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        attachments: &[AttachmentId],
    ) -> Result<(), AppError>;
    async fn list_for_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<Attachment>, AppError>;
    async fn delete_unattached(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String), AppError>;
    async fn claim_expired_pending_uploads(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<ExpiredAttachmentUpload>, AppError>;
    async fn release_expired_pending_uploads(&self, ids: &[AttachmentId]) -> Result<(), AppError>;
    async fn purge_expired_pending_uploads(
        &self,
        ids: &[AttachmentId],
        now: OffsetDateTime,
    ) -> Result<u64, AppError>;
}

#[derive(Debug, Clone)]
pub struct ExpiredAttachmentUpload {
    pub id: AttachmentId,
    pub upload_key: String,
    pub storage_key: String,
}

#[async_trait]
pub trait AttachmentStorage: Send + Sync {
    async fn presign_upload(
        &self,
        storage_key: &str,
        content_type: &str,
        expires_in: std::time::Duration,
    ) -> Result<String, AppError>;
    async fn inspect_upload(&self, storage_key: &str) -> Result<(i64, Vec<u8>), AppError>;
    async fn promote_upload(&self, upload_key: &str, storage_key: &str) -> Result<(), AppError>;
    async fn presign_download(
        &self,
        storage_key: &str,
        file_name: &str,
        expires_in: std::time::Duration,
    ) -> Result<String, AppError>;
    /// Short-lived inline URL for an already verified image. The response type
    /// is the caller-supplied, sniffed raster image type.
    async fn presign_preview(
        &self,
        storage_key: &str,
        media_type: &str,
        expires_in: std::time::Duration,
    ) -> Result<String, AppError>;
    /// Stream an object's bytes without loading it into memory.
    async fn open_object(&self, storage_key: &str) -> Result<AttachmentReader, AppError>;
    async fn delete(&self, storage_key: &str) -> Result<(), AppError>;
}

pub type AttachmentReader = Box<dyn tokio::io::AsyncRead + Send + Unpin>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanVerdict {
    Clean,
    Infected,
}

/// Malware scanner for uploaded bytes. An `Err` means the scan could not be
/// completed; callers must treat that as "not safe", never as clean.
#[async_trait]
pub trait AttachmentScanner: Send + Sync {
    async fn scan(&self, object: AttachmentReader) -> Result<ScanVerdict, AppError>;
}

#[derive(Debug, Clone, Copy)]
pub struct SpamSettings {
    pub message_limit: i32,
    pub new_member_limit: i32,
    pub new_member_hours: i32,
    pub mention_limit: i32,
    pub duplicate_limit: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct JoinControls {
    pub join_limit: i32,
    pub pause_seconds: i32,
    pub paused_until: Option<OffsetDateTime>,
}

pub struct CommunityMemberQuery {
    pub search: String,
    pub role_id: Option<RoleId>,
    pub timed_out: bool,
    pub after: Option<(String, uuid::Uuid)>,
    pub limit: usize,
}

pub struct CommunityMemberItem {
    pub user: User,
    pub timed_out: Option<bool>,
}

pub struct CommunityMemberPage {
    pub members: Vec<CommunityMemberItem>,
    pub next_cursor: Option<(String, uuid::Uuid)>,
    pub can_manage_members: bool,
}

#[async_trait]
pub trait CommunityRepository: Send + Sync {
    async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<JoinControls, AppError>;
    async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: JoinControls,
    ) -> Result<(), AppError>;
    async fn get_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<SpamSettings, AppError>;
    async fn set_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: SpamSettings,
    ) -> Result<(), AppError>;
    async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError>;
    async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError>;
    async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: TimeoutQuery,
    ) -> Result<TimeoutPage, AppError>;
    async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<(), AppError>;
    async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: BanQuery,
    ) -> Result<BanPage, AppError>;
    async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn create_report(
        &self,
        caller: UserId,
        community: CommunityId,
        target_user: Option<UserId>,
        target_message: Option<MessageId>,
        reason: &str,
    ) -> Result<(), AppError>;
    async fn moderation_history(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        query: ModerationHistoryQuery,
    ) -> Result<ModerationHistoryPage, AppError>;
    /// Current members plus anyone with a moderation record here, so former and
    /// banned members stay findable. Requires manage-members.
    async fn search_moderation_subjects(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: ModerationSubjectQuery,
    ) -> Result<ModerationSubjectPage, AppError>;
    /// Members with at least [`REPEAT_EVENT_MINIMUM`] moderation events since
    /// `since`, most recent activity first. Requires manage-members and never
    /// includes the caller.
    async fn repeat_offenders(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        since: OffsetDateTime,
        before: Option<ReportCursor>,
        limit: usize,
    ) -> Result<RepeatOffenderPage, AppError>;
    /// Requires manage-community. A community that never saved settings has the defaults.
    async fn get_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<EscalationSettings, AppError>;
    /// Requires manage-community and records an audit event.
    async fn set_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: EscalationSettings,
    ) -> Result<(), AppError>;
    /// Members the caller is allowed to time out who crossed the spam-block
    /// threshold. Requires manage-members; nothing is applied.
    async fn escalation_suggestions(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
    ) -> Result<EscalationSuggestions, AppError>;
    /// Clears a current suggestion until new blocks accumulate. Repeating it is harmless.
    async fn dismiss_escalation_suggestion(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    /// Notes about `subject`, newest first. Requires manage-members and is never
    /// available to the subject.
    async fn list_member_notes(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        before: Option<ReportCursor>,
        limit: usize,
    ) -> Result<MemberNotePage, AppError>;
    /// Idempotent by `note`: repeating the same request succeeds without a duplicate.
    async fn add_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: uuid::Uuid,
        body: &str,
    ) -> Result<(), AppError>;
    /// Only the author or the community owner may delete a note.
    async fn delete_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: uuid::Uuid,
    ) -> Result<(), AppError>;
    async fn list_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        query: ReportQuery,
    ) -> Result<ReportPage, AppError>;
    async fn bulk_resolve_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        reports: &[uuid::Uuid],
        resolution: &str,
    ) -> Result<(), AppError>;
    async fn resolve_report(
        &self,
        caller: UserId,
        community: CommunityId,
        report: uuid::Uuid,
        resolution: &str,
    ) -> Result<(), AppError>;
    /// Community audit events, newest first. Requires the community-management
    /// permission; callers without it get `NotFound`.
    async fn list_audit(
        &self,
        caller: UserId,
        community: CommunityId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError>;
    async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
        now: OffsetDateTime,
    ) -> Result<Community, AppError>;
    async fn list_for_member(&self, caller: UserId) -> Result<Vec<Community>, AppError>;
    async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError>;
    async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
    ) -> Result<(), AppError>;
    async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<(), AppError>;
    async fn members(&self, caller: UserId, community: CommunityId) -> Result<Vec<User>, AppError>;
    async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        query: CommunityMemberQuery,
    ) -> Result<CommunityMemberPage, AppError>;
    async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError>;
    async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    /// Creates a webhook for a text channel; the caller needs the manage-channels
    /// permission. Records an audit event.
    async fn create_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        name: String,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError>;
    async fn list_webhooks(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<Vec<Webhook>, AppError>;
    async fn delete_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
    ) -> Result<(), AppError>;
    async fn rotate_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError>;
    /// Whether `token_digest` is the secret of this live webhook. Lets a caller
    /// spend a rate-limit budget only for requests that know the secret.
    async fn verify_webhook(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
    ) -> Result<bool, AppError>;
    /// Posts as the webhook when `token_digest` matches. A wrong secret, an
    /// unknown webhook and a deleted channel all return `NotFound`.
    async fn post_webhook_message(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
        content: MessageContent,
        allowed_mentions: Vec<UserId>,
        now: OffsetDateTime,
    ) -> Result<Message, AppError>;
    async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
        max_uses: Option<i32>,
    ) -> Result<(), AppError>;
    async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError>;
    async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
    ) -> Result<(), AppError>;
    async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError>;
    async fn join(
        &self,
        caller: UserId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Community, AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
        now: OffsetDateTime,
    ) -> Result<Channel, AppError>;
    async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError>;
    async fn list_categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError>;
    async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError>;
    async fn delete_category(&self, caller: UserId, category: CategoryId) -> Result<(), AppError>;
    async fn list_channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError>;
    async fn can_join_voice(&self, caller: UserId, channel: ChannelId) -> Result<bool, AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        position: i32,
    ) -> Result<Channel, AppError>;
    async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError>;
    async fn create_role(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        permissions: u64,
    ) -> Result<Role, AppError>;
    async fn list_roles(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Role>, AppError>;
    async fn update_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
        name: &str,
        permissions: u64,
        position: i32,
    ) -> Result<Role, AppError>;
    async fn delete_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
    ) -> Result<(), AppError>;
    async fn assign_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError>;
    async fn member_role_ids(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<Vec<uuid::Uuid>, AppError>;
    async fn channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
    ) -> Result<(u64, u64, i64), AppError>;
    async fn remove_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError>;
    async fn set_channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
        allow: u64,
        deny: u64,
        expected_revision: Option<i64>,
    ) -> Result<CommunityId, AppError>;
}

#[derive(Debug, Clone, Copy)]
pub enum ReportStatus {
    Open,
    Resolved,
    All,
}
#[derive(Debug, Clone, Copy)]
pub enum ReportKind {
    User,
    Message,
}
#[derive(Debug, Clone, Copy)]
pub struct ReportCursor {
    pub created_at: OffsetDateTime,
    pub id: uuid::Uuid,
}
impl ReportCursor {
    pub fn encode(self) -> String {
        format!(
            "{}_{}",
            self.created_at.unix_timestamp_nanos() / 1_000,
            self.id
        )
    }
    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let nanos = micros.parse::<i128>().ok()?.checked_mul(1_000)?;
        Some(Self {
            created_at: OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?,
            id: uuid::Uuid::parse_str(id).ok()?,
        })
    }
}
pub struct ReportQuery {
    pub status: ReportStatus,
    pub kind: Option<ReportKind>,
    pub after: Option<ReportCursor>,
    pub limit: usize,
}
pub struct ReportPage {
    pub reports: Vec<CommunityReport>,
    pub next_cursor: Option<ReportCursor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModerationCategory {
    Reports,
    Bans,
    Timeouts,
    Removals,
    Spam,
}
pub struct ModerationHistoryQuery {
    pub category: Option<ModerationCategory>,
    /// Inclusive lower bound.
    pub since: Option<OffsetDateTime>,
    /// Exclusive upper bound.
    pub until: Option<OffsetDateTime>,
    pub before: Option<ReportCursor>,
    pub limit: usize,
}
pub struct ModerationSubjectQuery {
    pub search: String,
    pub after: Option<(String, uuid::Uuid)>,
    pub limit: usize,
}
#[derive(serde::Serialize)]
pub struct ModerationSubject {
    pub id: uuid::Uuid,
    pub username: String,
    /// `member`, `banned` or `former`.
    pub status: String,
}
pub struct ModerationSubjectPage {
    pub members: Vec<ModerationSubject>,
    pub next_cursor: Option<(String, uuid::Uuid)>,
}
/// Events needed in the period before a member is listed. A burst of blocked
/// messages within a minute is stored, and counted, as one event.
pub const REPEAT_EVENT_MINIMUM: i64 = 3;

/// Plain counts for a moderator to judge; deliberately not a score.
#[derive(serde::Serialize)]
pub struct RepeatOffender {
    pub id: uuid::Uuid,
    pub username: String,
    /// `member`, `banned` or `former`.
    pub status: String,
    pub open_reports: i64,
    pub resolved_reports: i64,
    /// Distinct people behind those reports.
    pub reporters: i64,
    pub blocked_attempts: i64,
    pub timeouts: i64,
    pub bans: i64,
    pub removals: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_event_at: OffsetDateTime,
}
pub struct RepeatOffenderPage {
    pub members: Vec<RepeatOffender>,
    pub next_cursor: Option<ReportCursor>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationSettings {
    pub enabled: bool,
    /// Spam-block records within the window that raise a suggestion.
    pub block_threshold: i32,
    pub window_hours: i32,
    /// The timeout length offered to the moderator.
    pub timeout_minutes: i32,
}
impl Default for EscalationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            block_threshold: 3,
            window_hours: 24,
            timeout_minutes: 60,
        }
    }
}
#[derive(serde::Serialize)]
pub struct EscalationSuggestion {
    pub id: uuid::Uuid,
    pub username: String,
    pub block_records: i64,
    pub blocked_attempts: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_blocked_at: OffsetDateTime,
}
#[derive(serde::Serialize)]
pub struct EscalationSuggestions {
    #[serde(flatten)]
    pub settings: EscalationSettingsSummary,
    pub members: Vec<EscalationSuggestion>,
}
/// The settings a moderator needs to read a suggestion.
#[derive(serde::Serialize)]
pub struct EscalationSettingsSummary {
    pub enabled: bool,
    pub window_hours: i32,
    pub timeout_minutes: i32,
}

#[derive(serde::Serialize)]
pub struct MemberNote {
    pub id: uuid::Uuid,
    pub author_username: Option<String>,
    pub body: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub can_delete: bool,
}
pub struct MemberNotePage {
    pub notes: Vec<MemberNote>,
    pub next_cursor: Option<ReportCursor>,
}

pub struct ModerationHistoryPage {
    pub entries: Vec<ModerationHistoryEntry>,
    pub next_cursor: Option<ReportCursor>,
}
#[derive(serde::Serialize)]
pub struct ModerationHistoryEntry {
    pub id: uuid::Uuid,
    pub event_type: String,
    pub details: serde_json::Value,
    /// Who took the action. Absent for reports and automated blocks.
    pub actor_username: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub struct CommunityReport {
    pub id: uuid::Uuid,
    pub reporter_id: Option<uuid::Uuid>,
    pub target_user_id: Option<uuid::Uuid>,
    pub target_message_id: Option<uuid::Uuid>,
    pub target_kind: String,
    pub target_username: Option<String>,
    pub channel_name: Option<String>,
    pub message_content: Option<String>,
    pub evidence_content: Option<String>,
    pub reason: String,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolved_by: Option<uuid::Uuid>,
    pub resolution: Option<String>,
}

#[derive(Clone, Copy)]
pub enum BanKind {
    All,
    Permanent,
    Temporary,
}

pub struct BanQuery {
    pub after: Option<ReportCursor>,
    pub kind: BanKind,
    pub search: String,
    pub limit: usize,
}
pub struct BanPage {
    pub bans: Vec<CommunityBan>,
    pub next_cursor: Option<ReportCursor>,
}

pub struct CommunityBan {
    pub user_id: uuid::Uuid,
    pub username: String,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
}

pub struct TimeoutQuery {
    pub after: Option<ReportCursor>,
    pub search: String,
    pub within_hours: Option<i32>,
    pub limit: usize,
}
pub struct TimeoutPage {
    pub timeouts: Vec<CommunityTimeout>,
    pub next_cursor: Option<ReportCursor>,
}
pub struct CommunityTimeout {
    pub user_id: uuid::Uuid,
    pub username: String,
    pub expires_at: OffsetDateTime,
}

#[async_trait]
pub trait OutboxRepository: Send + Sync {
    /// Claim up to `limit` undispatched events for this instance with a lease and
    /// return the messages they describe, oldest first. Instances sharing the
    /// database receive disjoint events; an unfinished claim becomes available
    /// again when its lease expires.
    async fn pending_messages(
        &self,
        limit: usize,
    ) -> Result<Vec<rustchat_domain::message::Message>, AppError>;
    async fn mark_message_published(&self, message_id: MessageId) -> Result<(), AppError>;
    /// The current state of one message, as dispatched to realtime clients.
    async fn message_by_id(
        &self,
        message_id: MessageId,
    ) -> Result<Option<rustchat_domain::message::Message>, AppError>;
}

/// Tells the other server instances about a realtime event. Events are hints:
/// clients recover anything missed from durable history, so implementations
/// never block the caller and may drop events under load.
pub trait EventBus: Send + Sync {
    fn publish(&self, topic: &str, payload: serde_json::Value);
}

/// Used when a single instance runs: there is nobody else to tell.
pub struct NoEventBus;

impl EventBus for NoEventBus {
    fn publish(&self, _topic: &str, _payload: serde_json::Value) {}
}

/// Which users have a live WebSocket on any instance. The store decides the
/// transitions: `connect` is true only when the user was not already online
/// elsewhere, and `disconnect` only when no instance still has them.
#[async_trait]
pub trait PresenceStore: Send + Sync {
    async fn connect(&self, user: UserId) -> Result<bool, AppError>;
    async fn disconnect(&self, user: UserId) -> Result<bool, AppError>;
    async fn online(&self, users: &[UserId])
    -> Result<std::collections::HashSet<UserId>, AppError>;
    /// Keep this instance's connections alive; call periodically.
    async fn refresh(&self) -> Result<(), AppError>;
}

#[async_trait]
pub trait SessionRepository: Send + Sync {
    async fn insert(&self, session: NewSession) -> Result<(), AppError>;
    /// Find a session by token digest that is neither revoked nor expired at `now`.
    async fn find_active(
        &self,
        digest: &TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Option<ActiveSession>, AppError>;
    async fn list_active(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<Vec<Session>, AppError>;
    /// Record activity for the session.
    async fn touch(&self, session_id: SessionId, now: OffsetDateTime) -> Result<(), AppError>;
    /// Replace the session token, keeping `old_digest` valid until `grace_until`.
    /// Succeeds only while `old_digest` is still the current token, so concurrent
    /// rotations of one session cannot both win. Returns whether it rotated.
    async fn rotate_token(
        &self,
        session_id: SessionId,
        old_digest: &TokenDigest,
        new_digest: &TokenDigest,
        now: OffsetDateTime,
        grace_until: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Revoke a session only if it belongs to `user_id`. Returns whether a
    /// session was revoked.
    async fn revoke(
        &self,
        user_id: UserId,
        session_id: SessionId,
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Replace the user's password hash and revoke every other live session
    /// atomically, retaining the session used to authorize the change.
    async fn update_password_and_revoke_other_sessions(
        &self,
        user_id: UserId,
        current_session_id: SessionId,
        password_hash: String,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
}

#[async_trait]
pub trait PasswordHasher: Send + Sync {
    async fn hash(&self, password: PlainPassword) -> Result<String, AppError>;
    async fn verify(&self, password: PlainPassword, hash: String) -> Result<bool, AppError>;
    /// Spend the same effort as `verify` against a fixed dummy hash, so that
    /// login timing does not reveal whether an account exists.
    async fn verify_dummy(&self, password: PlainPassword) -> Result<(), AppError>;
}

pub trait TokenService: Send + Sync {
    fn generate(&self) -> NewToken;
    /// A human-typable single-use recovery code (about 80 bits), for example
    /// `k3m9-x2pq-7vhd-4tnw`.
    fn recovery_code(&self) -> String;
    fn digest(&self, raw: &str) -> TokenDigest;
}

#[async_trait]
pub trait EmailDelivery: Send + Sync {
    async fn send(
        &self,
        recipient: &EmailAddress,
        subject: &str,
        text: &str,
    ) -> Result<(), AppError>;
}

pub trait Clock: Send + Sync {
    fn now(&self) -> OffsetDateTime;
}

/// At most `max` events per `window`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitRule {
    pub max: u32,
    pub window: time::Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    Allowed,
    Limited { retry_after: time::Duration },
}

/// Counts events per key within a window. Implementations must keep their
/// memory bounded regardless of how many distinct keys are presented.
///
/// `check` does not consume budget; callers `record` events explicitly so a
/// policy can decide which outcomes count (every attempt, or failures only).
#[async_trait]
pub trait RateLimiter: Send + Sync {
    async fn check(
        &self,
        key: &str,
        rule: RateLimitRule,
        now: OffsetDateTime,
    ) -> Result<RateLimitDecision, AppError>;
    async fn record(
        &self,
        key: &str,
        rule: RateLimitRule,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn reset(&self, key: &str) -> Result<(), AppError>;
}
