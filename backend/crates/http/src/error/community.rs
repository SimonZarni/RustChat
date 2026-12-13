//! Communities, membership, moderation and their integrations.

use super::*;

pub(super) fn describe(error: AppError) -> Problem {
    use AppError as E;
    match error {
        E::JoinPaused { .. } => problem(
            StatusCode::TOO_MANY_REQUESTS,
            "JOINS_PAUSED",
            "This community has temporarily paused new joins. Please try again later.",
        ),
        E::InvalidPost => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_POST",
            "A forum post needs a title of up to 120 characters, and only a forum takes one.",
        ),
        E::PostClosed => problem(
            StatusCode::CONFLICT,
            "POST_CLOSED",
            "This post is closed to new replies.",
        ),
        E::NotFound => problem(StatusCode::NOT_FOUND, "NOT_FOUND", "Resource not found."),
        E::CommunityOwnerCannotLeave => problem(
            StatusCode::CONFLICT,
            "COMMUNITY_OWNER_CANNOT_LEAVE",
            "Transfer community ownership before leaving.",
        ),
        E::InvalidOutgoingWebhook => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_OUTGOING_WEBHOOK",
            "Use a valid name, a public HTTPS destination and at least one supported event. A community can have up to 10 outgoing webhooks.",
        ),
        E::MemberTimedOut => problem(
            StatusCode::FORBIDDEN,
            "MEMBER_TIMED_OUT",
            "You are temporarily unable to send messages in this community.",
        ),
        E::SpamBlocked { reason } => problem(
            StatusCode::TOO_MANY_REQUESTS,
            "SPAM_BLOCKED",
            format!("Message blocked by spam controls: {reason}"),
        ),
        E::SlowMode { retry_after_secs } => problem(
            StatusCode::TOO_MANY_REQUESTS,
            "SLOW_MODE",
            format!("Slow mode is active. Try again in {retry_after_secs} seconds."),
        ),
        E::MemberNoteLimit => problem(
            StatusCode::CONFLICT,
            "NOTE_LIMIT",
            "This member already has 100 notes. Delete one to add another.",
        ),
        E::PinnedMessageLimit => problem(
            StatusCode::CONFLICT,
            "PIN_LIMIT",
            "This conversation already has 50 pinned messages.",
        ),
        E::ChannelOverrideConflict => problem(
            StatusCode::CONFLICT,
            "CHANNEL_OVERRIDE_CONFLICT",
            "Channel permissions changed. Reload before saving.",
        ),
        other => unmapped(&other),
    }
}
