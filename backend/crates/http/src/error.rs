//! Structured, non-sensitive API errors.

mod account;
mod attachments;
mod community;
mod messaging;
mod sign_in;

use std::borrow::Cow;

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

/// Response headers aside, how an error appears to clients.
struct Problem {
    status: StatusCode,
    code: &'static str,
    message: Cow<'static, str>,
}

fn problem(
    status: StatusCode,
    code: &'static str,
    message: impl Into<Cow<'static, str>>,
) -> Problem {
    Problem {
        status,
        code,
        message: message.into(),
    }
}

/// Assigns every error to a family. The match is exhaustive, so a new error does not
/// compile until it has been given one.
fn describe(error: AppError) -> Problem {
    use AppError as E;
    match error {
        E::InvalidUsername(..)
        | E::InvalidEmail(..)
        | E::InvalidPassword(..)
        | E::UsernameTaken
        | E::EmailTaken
        | E::RegistrationClosed
        | E::InvalidCredentials
        | E::Unauthenticated
        | E::RateLimited { .. }
        | E::MfaRequired
        | E::MfaUnavailable
        | E::MfaAlreadyEnabled
        | E::InvalidMfaCode
        | E::InvalidAccountToken
        | E::EmailUnavailable
        | E::EmailAddressInUse => sign_in::describe(error),
        E::InvalidProfile
        | E::AccountOwnsCommunities
        | E::InvalidAccountConfirmation
        | E::InstanceAdminRequired
        | E::CannotSuspendSelf
        | E::CannotModifyInstanceAdmin
        | E::SocialConflict
        | E::InvalidNotificationPreferences
        | E::WebPushUnavailable
        | E::WebPushSubscriptionLimit => account::describe(error),
        E::JoinPaused { .. }
        | E::CommunityOwnerCannotLeave
        | E::InvalidOutgoingWebhook
        | E::MemberTimedOut
        | E::SpamBlocked { .. }
        | E::SlowMode { .. }
        | E::MemberNoteLimit
        | E::PinnedMessageLimit
        | E::ChannelOverrideConflict
        | E::InvalidPost
        | E::PostClosed
        | E::NotFound => community::describe(error),
        E::InvalidConversationRequest
        | E::InvalidConversationName(..)
        | E::ConversationMemberLimit
        | E::InvalidMessage(..)
        | E::IdempotencyConflict
        | E::InvalidReadCursor
        | E::InvalidDeliveryCursor
        | E::InvalidReaction(..)
        | E::InvalidReactionRequest
        | E::InvalidSearch
        | E::DraftConflict
        | E::InvalidDraft
        | E::DraftLimit
        | E::VoiceUnavailable
        | E::VoiceServerUnreachable(..)
        | E::VoiceCallConflict => messaging::describe(error),
        E::InvalidAttachmentRequest
        | E::AttachmentLimitExceeded
        | E::InvalidAttachmentContent(..)
        | E::AttachmentRejected
        | E::AttachmentScanUnavailable
        | E::AttachmentStorageUnavailable => attachments::describe(error),
        E::Internal(detail) => {
            // Log the cause server-side; never return it to the client.
            tracing::error!(error = %detail, "internal error");
            internal()
        }
    }
}

fn internal() -> Problem {
    problem(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL",
        "An internal error occurred.",
    )
}

/// Only reached if a family receives an error it has no row for.
fn unmapped(error: &AppError) -> Problem {
    tracing::error!(error = %error, "error has no client mapping");
    internal()
}

/// Seconds a client should wait, for errors that carry a `Retry-After` header.
fn retry_after(error: &AppError) -> Option<u64> {
    use AppError as E;
    match *error {
        E::RateLimited { retry_after_secs }
        | E::JoinPaused { retry_after_secs }
        | E::SlowMode { retry_after_secs } => Some(retry_after_secs),
        _ => None,
    }
}

fn app_response(error: AppError) -> Response {
    let wait = retry_after(&error);
    let found = describe(error);
    let mut response = body(found.status, found.code, found.message);
    if let Some(seconds) = wait {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    }
    response
}

impl IntoResponse for ApiError {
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
            Self::App(error) => app_response(error),
        }
    }
}
