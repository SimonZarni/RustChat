//! Profiles, account removal, instance administration and notifications.

use super::*;

pub(super) fn describe(error: AppError) -> Problem {
    use AppError as E;
    match error {
        E::InvalidNotificationPreferences => problem(
            StatusCode::BAD_REQUEST,
            "INVALID_NOTIFICATION_PREFERENCES",
            "Notification preferences are invalid.",
        ),
        E::WebPushUnavailable => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "WEB_PUSH_UNAVAILABLE",
            "Background notifications are not configured on this server.",
        ),
        E::WebPushSubscriptionLimit => problem(
            StatusCode::TOO_MANY_REQUESTS,
            "WEB_PUSH_SUBSCRIPTION_LIMIT",
            "This account has reached its device notification limit.",
        ),
        E::AccountOwnsCommunities => problem(
            StatusCode::CONFLICT,
            "ACCOUNT_OWNS_COMMUNITIES",
            "Transfer community ownership before deactivating or deleting this account.",
        ),
        E::InvalidAccountConfirmation => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "CONFIRMATION_REQUIRED",
            "Set confirm to true to delete this account.",
        ),
        E::InstanceAdminRequired => problem(
            StatusCode::FORBIDDEN,
            "INSTANCE_ADMIN_REQUIRED",
            "Instance administrator privileges are required.",
        ),
        E::CannotSuspendSelf => problem(
            StatusCode::CONFLICT,
            "CANNOT_SUSPEND_SELF",
            "Administrators cannot suspend their own account.",
        ),
        E::CannotModifyInstanceAdmin => problem(
            StatusCode::CONFLICT,
            "CANNOT_MODIFY_INSTANCE_ADMIN",
            "Configured instance administrator accounts cannot be modified here.",
        ),
        E::SocialConflict => problem(
            StatusCode::CONFLICT,
            "SOCIAL_CONFLICT",
            "That relationship action conflicts with the current state.",
        ),
        E::InvalidProfile => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            "Display name must be at most 64 characters and bio at most 280 characters.",
        ),
        other => unmapped(&other),
    }
}
