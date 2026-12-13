use rustchat_domain::{
    attachment::AttachmentError,
    conversation::ConversationNameError,
    identity::{EmailAddressError, PasswordError, UsernameError},
    message::{MessageContentError, ReactionEmojiError},
};

/// Errors returned by application use cases. `Internal` carries a
/// diagnostic for server-side logs only and must never reach clients.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("invalid username: {0}")]
    InvalidUsername(#[from] UsernameError),
    #[error("invalid email: {0}")]
    InvalidEmail(#[from] EmailAddressError),
    #[error("invalid password: {0}")]
    InvalidPassword(#[from] PasswordError),
    #[error("username is already taken")]
    UsernameTaken,
    #[error("email is already associated with an account")]
    EmailTaken,
    #[error("registration is closed")]
    RegistrationClosed,
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("not authenticated")]
    Unauthenticated,
    #[error("too many attempts; retry after {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },
    #[error("community joins are temporarily paused; retry after {retry_after_secs}s")]
    JoinPaused { retry_after_secs: u64 },
    #[error("not found")]
    NotFound,
    #[error("community ownership must be transferred before leaving")]
    CommunityOwnerCannotLeave,
    #[error("transfer community ownership before deleting this account")]
    AccountOwnsCommunities,
    #[error("explicit account deletion confirmation is required")]
    InvalidAccountConfirmation,
    #[error("email delivery is not configured")]
    EmailUnavailable,
    #[error("instance administrator privileges are required")]
    InstanceAdminRequired,
    #[error("administrators cannot suspend their own account")]
    CannotSuspendSelf,
    #[error("administrator accounts cannot be modified here")]
    CannotModifyInstanceAdmin,
    #[error("account token is invalid or expired")]
    InvalidAccountToken,
    #[error("email address is already verified by another account")]
    EmailAddressInUse,
    #[error("a second factor is required")]
    MfaRequired,
    #[error("multi-factor authentication is not configured on this server")]
    MfaUnavailable,
    #[error("multi-factor authentication is already enabled")]
    MfaAlreadyEnabled,
    #[error("the verification code is invalid or has expired")]
    InvalidMfaCode,
    #[error("conversation request is invalid")]
    InvalidConversationRequest,
    #[error("outgoing webhook settings are invalid")]
    InvalidOutgoingWebhook,
    #[error("you are temporarily unable to send messages in this community")]
    MemberTimedOut,
    #[error("slow mode is active; retry in {retry_after_secs} seconds")]
    SlowMode { retry_after_secs: u64 },
    #[error("message blocked by community spam controls: {reason}")]
    SpamBlocked { reason: &'static str },
    #[error("social operation conflicts with the current relationship state")]
    SocialConflict,
    #[error("conversation member limit reached")]
    ConversationMemberLimit,
    #[error("the conversation has reached its pinned message limit")]
    PinnedMessageLimit,
    #[error("the member has reached the moderator note limit")]
    MemberNoteLimit,
    #[error("draft has changed on another device")]
    DraftConflict,
    #[error("channel override changed on another device")]
    ChannelOverrideConflict,
    #[error("invalid draft")]
    InvalidDraft,
    #[error("draft limit reached")]
    DraftLimit,
    #[error("invalid group name: {0}")]
    InvalidConversationName(#[from] ConversationNameError),
    #[error("invalid message: {0}")]
    InvalidMessage(#[from] MessageContentError),
    #[error("invalid reaction: {0}")]
    InvalidReaction(#[from] ReactionEmojiError),
    #[error("idempotency key was already used with different content")]
    IdempotencyConflict,
    #[error("profile field is outside its allowed length")]
    InvalidProfile,
    #[error("read cursor cannot exceed the latest conversation sequence")]
    InvalidReadCursor,
    #[error("notification preference request is invalid")]
    InvalidNotificationPreferences,
    #[error("web push is not configured")]
    WebPushUnavailable,
    #[error("web push subscription limit reached")]
    WebPushSubscriptionLimit,
    #[error("voice service is not configured")]
    VoiceUnavailable,
    #[error("the voice server could not be reached: {0}")]
    VoiceServerUnreachable(String),
    #[error("a voice call is already ringing in this conversation")]
    VoiceCallConflict,
    #[error("delivery cursor cannot exceed the latest conversation sequence")]
    InvalidDeliveryCursor,
    #[error("reaction request is invalid")]
    InvalidReactionRequest,
    #[error("search request is invalid")]
    InvalidSearch,
    #[error("attachment request is invalid")]
    InvalidAttachmentRequest,
    #[error("attachment quota or size limit was exceeded")]
    AttachmentLimitExceeded,
    #[error("uploaded attachment content is not allowed")]
    InvalidAttachmentContent(#[from] AttachmentError),
    #[error("attachment was rejected by the malware scanner")]
    AttachmentRejected,
    #[error("attachment could not be scanned")]
    AttachmentScanUnavailable,
    #[error("attachment storage is not configured")]
    AttachmentStorageUnavailable,
    #[error("a forum post needs a title, and only a forum takes one")]
    InvalidPost,
    #[error("this post is closed to replies")]
    PostClosed,
    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }
}
