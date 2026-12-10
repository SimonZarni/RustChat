//! Structured, non-sensitive API errors.

use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use rustchat_application::error::AppError;
use serde::Serialize;

pub enum ApiError {
    App(AppError),
    OriginNotAllowed,
    /// Malformed, oversized or wrongly typed request body.
    BadRequest(StatusCode),
}

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        Self::BadRequest(rejection.status())
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Serialize)]
struct ErrorDetail {
    code: &'static str,
    message: String,
}

fn body(status: StatusCode, code: &'static str, message: impl Into<String>) -> Response {
    let body = ErrorBody {
        error: ErrorDetail {
            code,
            message: message.into(),
        },
    };
    (status, Json(body)).into_response()
}

impl IntoResponse for ApiError {
    #[expect(clippy::too_many_lines, reason = "predates the limit")]
    fn into_response(self) -> Response {
        match self {
            Self::OriginNotAllowed => body(
                StatusCode::FORBIDDEN,
                "ORIGIN_NOT_ALLOWED",
                "This request origin is not allowed.",
            ),
            Self::BadRequest(status) if status == StatusCode::PAYLOAD_TOO_LARGE => body(
                status,
                "PAYLOAD_TOO_LARGE",
                "The request body is too large.",
            ),
            Self::BadRequest(status) => body(
                status,
                "BAD_REQUEST",
                "The request body is missing or malformed.",
            ),
            Self::App(error) => match error {
                // Validation messages come from the domain and are safe to show.
                AppError::InvalidUsername(e) => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "VALIDATION_ERROR",
                    e.to_string(),
                ),
                AppError::InvalidEmail(e) => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "VALIDATION_ERROR",
                    e.to_string(),
                ),
                AppError::InvalidPassword(e) => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "VALIDATION_ERROR",
                    e.to_string(),
                ),
                AppError::UsernameTaken => body(
                    StatusCode::CONFLICT,
                    "USERNAME_TAKEN",
                    "That username or email is already in use.",
                ),
                AppError::EmailTaken => body(
                    StatusCode::CONFLICT,
                    "USERNAME_TAKEN",
                    "That username or email is already in use.",
                ),
                AppError::RegistrationClosed => body(
                    StatusCode::FORBIDDEN,
                    "REGISTRATION_CLOSED",
                    "Registration is not open on this server.",
                ),
                AppError::InvalidCredentials => body(
                    StatusCode::UNAUTHORIZED,
                    "INVALID_CREDENTIALS",
                    "Invalid username or password.",
                ),
                AppError::Unauthenticated => body(
                    StatusCode::UNAUTHORIZED,
                    "UNAUTHENTICATED",
                    "Authentication is required.",
                ),
                AppError::RateLimited { retry_after_secs } => {
                    let mut response = body(
                        StatusCode::TOO_MANY_REQUESTS,
                        "RATE_LIMITED",
                        "Too many attempts. Please wait before trying again.",
                    );
                    response
                        .headers_mut()
                        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after_secs));
                    response
                }
                AppError::JoinPaused { retry_after_secs } => {
                    let mut response = body(
                        StatusCode::TOO_MANY_REQUESTS,
                        "JOINS_PAUSED",
                        "This community has temporarily paused new joins. Please try again later.",
                    );
                    response
                        .headers_mut()
                        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after_secs));
                    response
                }
                AppError::NotFound => {
                    body(StatusCode::NOT_FOUND, "NOT_FOUND", "Resource not found.")
                }
                AppError::InvalidNotificationPreferences => body(
                    StatusCode::BAD_REQUEST,
                    "INVALID_NOTIFICATION_PREFERENCES",
                    "Notification preferences are invalid.",
                ),
                AppError::WebPushUnavailable => body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "WEB_PUSH_UNAVAILABLE",
                    "Background notifications are not configured on this server.",
                ),
                AppError::WebPushSubscriptionLimit => body(
                    StatusCode::TOO_MANY_REQUESTS,
                    "WEB_PUSH_SUBSCRIPTION_LIMIT",
                    "This account has reached its device notification limit.",
                ),
                AppError::VoiceUnavailable => body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "VOICE_UNAVAILABLE",
                    "Voice service is not configured on this server.",
                ),
                AppError::VoiceCallConflict => body(
                    StatusCode::CONFLICT,
                    "VOICE_CALL_CONFLICT",
                    "A call is already ringing in this conversation.",
                ),
                AppError::CommunityOwnerCannotLeave => body(
                    StatusCode::CONFLICT,
                    "COMMUNITY_OWNER_CANNOT_LEAVE",
                    "Transfer community ownership before leaving.",
                ),
                AppError::AccountOwnsCommunities => body(
                    StatusCode::CONFLICT,
                    "ACCOUNT_OWNS_COMMUNITIES",
                    "Transfer community ownership before deactivating or deleting this account.",
                ),
                AppError::InvalidAccountConfirmation => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "CONFIRMATION_REQUIRED",
                    "Set confirm to true to delete this account.",
                ),
                AppError::EmailUnavailable => body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "EMAIL_UNAVAILABLE",
                    "Account email delivery is not configured on this server.",
                ),
                AppError::InstanceAdminRequired => body(
                    StatusCode::FORBIDDEN,
                    "INSTANCE_ADMIN_REQUIRED",
                    "Instance administrator privileges are required.",
                ),
                AppError::CannotSuspendSelf => body(
                    StatusCode::CONFLICT,
                    "CANNOT_SUSPEND_SELF",
                    "Administrators cannot suspend their own account.",
                ),
                AppError::CannotModifyInstanceAdmin => body(
                    StatusCode::CONFLICT,
                    "CANNOT_MODIFY_INSTANCE_ADMIN",
                    "Configured instance administrator accounts cannot be modified here.",
                ),
                AppError::EmailAddressInUse => body(
                    StatusCode::CONFLICT,
                    "EMAIL_ADDRESS_IN_USE",
                    "Another account has already verified this email address.",
                ),
                AppError::MfaRequired => body(
                    StatusCode::UNAUTHORIZED,
                    "MFA_REQUIRED",
                    "A verification code is required to sign in.",
                ),
                AppError::MfaUnavailable => body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "MFA_UNAVAILABLE",
                    "Multi-factor authentication is not configured on this server.",
                ),
                AppError::MfaAlreadyEnabled => body(
                    StatusCode::CONFLICT,
                    "MFA_ALREADY_ENABLED",
                    "Multi-factor authentication is already enabled.",
                ),
                AppError::InvalidMfaCode => body(
                    StatusCode::UNAUTHORIZED,
                    "INVALID_MFA_CODE",
                    "The verification code is invalid or has expired.",
                ),
                AppError::InvalidAccountToken => body(
                    StatusCode::BAD_REQUEST,
                    "INVALID_ACCOUNT_TOKEN",
                    "The account link is invalid or expired. Request a new one.",
                ),
                AppError::InvalidConversationRequest => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_CONVERSATION",
                    "The conversation request is invalid.",
                ),
                AppError::InvalidOutgoingWebhook => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_OUTGOING_WEBHOOK",
                    "Use a valid name, a public HTTPS destination and at least one supported event. A community can have up to 10 outgoing webhooks.",
                ),
                AppError::MemberTimedOut => body(
                    StatusCode::FORBIDDEN,
                    "MEMBER_TIMED_OUT",
                    "You are temporarily unable to send messages in this community.",
                ),
                AppError::SpamBlocked { reason } => body(
                    StatusCode::TOO_MANY_REQUESTS,
                    "SPAM_BLOCKED",
                    format!("Message blocked by spam controls: {reason}"),
                ),
                AppError::SlowMode { retry_after_secs } => {
                    let mut response = body(
                        StatusCode::TOO_MANY_REQUESTS,
                        "SLOW_MODE",
                        format!("Slow mode is active. Try again in {retry_after_secs} seconds."),
                    );
                    response
                        .headers_mut()
                        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after_secs));
                    response
                }
                AppError::SocialConflict => body(
                    StatusCode::CONFLICT,
                    "SOCIAL_CONFLICT",
                    "That relationship action conflicts with the current state.",
                ),
                AppError::ConversationMemberLimit => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "MEMBER_LIMIT",
                    "The conversation member limit was reached.",
                ),
                AppError::MemberNoteLimit => body(
                    StatusCode::CONFLICT,
                    "NOTE_LIMIT",
                    "This member already has 100 notes. Delete one to add another.",
                ),
                AppError::PinnedMessageLimit => body(
                    StatusCode::CONFLICT,
                    "PIN_LIMIT",
                    "This conversation already has 50 pinned messages.",
                ),
                AppError::ChannelOverrideConflict => body(
                    StatusCode::CONFLICT,
                    "CHANNEL_OVERRIDE_CONFLICT",
                    "Channel permissions changed. Reload before saving.",
                ),
                AppError::DraftConflict => body(
                    StatusCode::CONFLICT,
                    "DRAFT_CONFLICT",
                    "The draft changed on another device.",
                ),
                AppError::InvalidDraft => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_DRAFT",
                    "The draft is too long or the revision is invalid.",
                ),
                AppError::DraftLimit => body(
                    StatusCode::CONFLICT,
                    "DRAFT_LIMIT",
                    "This conversation has reached its draft limit.",
                ),
                AppError::InvalidConversationName(e) => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "VALIDATION_ERROR",
                    e.to_string(),
                ),
                AppError::InvalidMessage(e) => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "VALIDATION_ERROR",
                    e.to_string(),
                ),
                AppError::IdempotencyConflict => body(
                    StatusCode::CONFLICT,
                    "IDEMPOTENCY_CONFLICT",
                    "The client message ID was already used with different content.",
                ),
                AppError::InvalidProfile => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "VALIDATION_ERROR",
                    "Display name must be at most 64 characters and bio at most 280 characters.",
                ),
                AppError::InvalidReadCursor => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_READ_CURSOR",
                    "Read position must be between zero and the latest message sequence.",
                ),
                AppError::InvalidDeliveryCursor => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_DELIVERY_CURSOR",
                    "Delivered position must be between zero and the latest message sequence.",
                ),
                AppError::InvalidReaction(e) => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_REACTION",
                    e.to_string(),
                ),
                AppError::InvalidReactionRequest => body(
                    StatusCode::BAD_REQUEST,
                    "INVALID_REACTION_REQUEST",
                    "Provide at most 100 valid message IDs.",
                ),
                AppError::InvalidSearch => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_SEARCH",
                    "Search for 2 to 100 characters, with a valid sender, dates and page size.",
                ),
                AppError::InvalidAttachmentRequest => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_ATTACHMENT_REQUEST",
                    "The attachment request is invalid.",
                ),
                AppError::AttachmentLimitExceeded => body(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "ATTACHMENT_LIMIT_EXCEEDED",
                    "The attachment exceeds the file-size or account-storage limit.",
                ),
                AppError::InvalidAttachmentContent(error) => body(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "UNSUPPORTED_ATTACHMENT_TYPE",
                    error.to_string(),
                ),
                AppError::AttachmentRejected => body(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "ATTACHMENT_REJECTED",
                    "The file was rejected by the safety scan and was not stored.",
                ),
                AppError::AttachmentScanUnavailable => body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "ATTACHMENT_SCAN_UNAVAILABLE",
                    "The file could not be scanned right now. Try completing the upload again shortly.",
                ),
                AppError::AttachmentStorageUnavailable => body(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "ATTACHMENT_STORAGE_UNAVAILABLE",
                    "Attachment storage is not configured.",
                ),
                AppError::Internal(detail) => {
                    // Log the cause server-side; never return it to the client.
                    tracing::error!(error = %detail, "internal error");
                    body(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "INTERNAL",
                        "An internal error occurred.",
                    )
                }
            },
        }
    }
}
