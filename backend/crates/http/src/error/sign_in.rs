//! Registration, sign-in, two-step verification and account links.

use super::*;

pub(super) fn describe(error: AppError) -> Problem {
    use AppError as E;
    match error {
        E::InvalidUsername(e) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            e.to_string(),
        ),
        E::InvalidEmail(e) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            e.to_string(),
        ),
        E::InvalidPassword(e) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            e.to_string(),
        ),
        E::UsernameTaken => problem(
            StatusCode::CONFLICT,
            "USERNAME_TAKEN",
            "That username or email is already in use.",
        ),
        E::EmailTaken => problem(
            StatusCode::CONFLICT,
            "USERNAME_TAKEN",
            "That username or email is already in use.",
        ),
        E::RegistrationClosed => problem(
            StatusCode::FORBIDDEN,
            "REGISTRATION_CLOSED",
            "Registration is not open on this server.",
        ),
        E::InvalidCredentials => problem(
            StatusCode::UNAUTHORIZED,
            "INVALID_CREDENTIALS",
            "Invalid username or password.",
        ),
        E::Unauthenticated => problem(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "Authentication is required.",
        ),
        E::RateLimited { .. } => problem(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            "Too many attempts. Please wait before trying again.",
        ),
        E::EmailUnavailable => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "EMAIL_UNAVAILABLE",
            "Account email delivery is not configured on this server.",
        ),
        E::EmailAddressInUse => problem(
            StatusCode::CONFLICT,
            "EMAIL_ADDRESS_IN_USE",
            "Another account has already verified this email address.",
        ),
        E::MfaRequired => problem(
            StatusCode::UNAUTHORIZED,
            "MFA_REQUIRED",
            "A verification code is required to sign in.",
        ),
        E::MfaUnavailable => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "MFA_UNAVAILABLE",
            "Multi-factor authentication is not configured on this server.",
        ),
        E::MfaAlreadyEnabled => problem(
            StatusCode::CONFLICT,
            "MFA_ALREADY_ENABLED",
            "Multi-factor authentication is already enabled.",
        ),
        E::InvalidMfaCode => problem(
            StatusCode::UNAUTHORIZED,
            "INVALID_MFA_CODE",
            "The verification code is invalid or has expired.",
        ),
        E::InvalidAccountToken => problem(
            StatusCode::BAD_REQUEST,
            "INVALID_ACCOUNT_TOKEN",
            "The account link is invalid or expired. Request a new one.",
        ),
        other => unmapped(&other),
    }
}
