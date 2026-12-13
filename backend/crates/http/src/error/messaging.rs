//! Conversations, messages, drafts, search and voice calls.

use super::*;

pub(super) fn describe(error: AppError) -> Problem {
    use AppError as E;
    match error {
        E::VoiceUnavailable => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "VOICE_UNAVAILABLE",
            "Voice service is not configured on this server.",
        ),
        E::VoiceServerUnreachable(detail) => {
            tracing::warn!(error = %detail, "voice server request failed");
            problem(
                StatusCode::BAD_GATEWAY,
                "VOICE_SERVER_UNREACHABLE",
                "The voice server could not be reached. Try again.",
            )
        }
        E::VoiceCallConflict => problem(
            StatusCode::CONFLICT,
            "VOICE_CALL_CONFLICT",
            "A call is already ringing in this conversation.",
        ),
        E::InvalidConversationRequest => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_CONVERSATION",
            "The conversation request is invalid.",
        ),
        E::ConversationMemberLimit => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "MEMBER_LIMIT",
            "The conversation member limit was reached.",
        ),
        E::DraftConflict => problem(
            StatusCode::CONFLICT,
            "DRAFT_CONFLICT",
            "The draft changed on another device.",
        ),
        E::InvalidDraft => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_DRAFT",
            "The draft is too long or the revision is invalid.",
        ),
        E::DraftLimit => problem(
            StatusCode::CONFLICT,
            "DRAFT_LIMIT",
            "This conversation has reached its draft limit.",
        ),
        E::InvalidConversationName(e) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            e.to_string(),
        ),
        E::InvalidMessage(e) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_ERROR",
            e.to_string(),
        ),
        E::IdempotencyConflict => problem(
            StatusCode::CONFLICT,
            "IDEMPOTENCY_CONFLICT",
            "The client message ID was already used with different content.",
        ),
        E::InvalidReadCursor => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_READ_CURSOR",
            "Read position must be between zero and the latest message sequence.",
        ),
        E::InvalidDeliveryCursor => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_DELIVERY_CURSOR",
            "Delivered position must be between zero and the latest message sequence.",
        ),
        E::InvalidReaction(e) => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_REACTION",
            e.to_string(),
        ),
        E::InvalidReactionRequest => problem(
            StatusCode::BAD_REQUEST,
            "INVALID_REACTION_REQUEST",
            "Provide at most 100 valid message IDs.",
        ),
        E::InvalidSearch => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_SEARCH",
            "Search for 2 to 100 characters, with a valid sender, dates and page size.",
        ),
        other => unmapped(&other),
    }
}
