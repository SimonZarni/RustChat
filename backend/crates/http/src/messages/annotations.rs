//! Reactions and pins.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{MessageDto, parse_id, parse_message_id};
#[derive(Serialize)]
pub struct MessageReactionDto {
    message_id: Uuid,
    emoji: String,
    count: i64,
    reacted_by_me: bool,
}

impl From<rustchat_domain::message::MessageReaction> for MessageReactionDto {
    fn from(reaction: rustchat_domain::message::MessageReaction) -> Self {
        Self {
            message_id: reaction.message_id.as_uuid(),
            emoji: reaction.emoji,
            count: reaction.count,
            reacted_by_me: reaction.reacted_by_me,
        }
    }
}

#[derive(Serialize)]
pub struct ReactionsEnvelope {
    reactions: Vec<MessageReactionDto>,
}

#[derive(Serialize)]
pub struct ReactionMutationEnvelope {
    sequence: i64,
    changed: bool,
    reactions: Vec<MessageReactionDto>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetReaction {
    emoji: String,
}

#[derive(Deserialize)]
pub struct ReactionsQuery {
    message_ids: Option<String>,
}

pub async fn list_reactions(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    Query(query): Query<ReactionsQuery>,
) -> Result<Json<ReactionsEnvelope>, ApiError> {
    let messages = query
        .message_ids
        .unwrap_or_default()
        .split(',')
        .filter(|value| !value.is_empty())
        .map(parse_message_id)
        .collect::<Result<Vec<_>, _>>()?;
    if messages.len() > 100 {
        return Err(ApiError::BadRequest(StatusCode::BAD_REQUEST));
    }
    let reactions = state
        .messages
        .list_reactions(auth.user.id, parse_id(&raw)?, &messages)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    Ok(Json(ReactionsEnvelope { reactions }))
}

pub async fn add_reaction(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
    ApiJson(body): ApiJson<SetReaction>,
) -> Result<Json<ReactionMutationEnvelope>, ApiError> {
    set_reaction(state, auth.user.id, conversation, message, body.emoji, true).await
}

pub async fn remove_reaction(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
    ApiJson(body): ApiJson<SetReaction>,
) -> Result<Json<ReactionMutationEnvelope>, ApiError> {
    set_reaction(
        state,
        auth.user.id,
        conversation,
        message,
        body.emoji,
        false,
    )
    .await
}

async fn set_reaction(
    state: AppState,
    user_id: rustchat_domain::identity::UserId,
    raw_conversation: String,
    raw_message: String,
    emoji: String,
    added: bool,
) -> Result<Json<ReactionMutationEnvelope>, ApiError> {
    let conversation = parse_id(&raw_conversation)?;
    let message_id = parse_message_id(&raw_message)?;
    let mutation = state
        .messages
        .set_reaction(user_id, conversation, message_id, emoji.clone(), added)
        .await?;
    if mutation.changed {
        state.publish_reaction(crate::ReactionEvent {
            conversation_id: conversation.as_uuid(),
            message_id: message_id.as_uuid(),
            user_id: user_id.as_uuid(),
            sequence: mutation.sequence,
            emoji,
            added,
            occurred_at: time::OffsetDateTime::now_utc(),
        });
    }
    Ok(Json(ReactionMutationEnvelope {
        sequence: mutation.sequence,
        changed: mutation.changed,
        reactions: mutation.reactions.into_iter().map(Into::into).collect(),
    }))
}

#[derive(Serialize)]
pub struct PinnedMessagesEnvelope {
    messages: Vec<MessageDto>,
}

pub async fn pinned_messages(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
) -> Result<Json<PinnedMessagesEnvelope>, ApiError> {
    let messages = state
        .messages
        .pinned_messages(auth.user.id, parse_id(&raw)?)
        .await?;
    Ok(Json(PinnedMessagesEnvelope {
        messages: messages.into_iter().map(Into::into).collect(),
    }))
}

pub async fn pin(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let conversation = parse_id(&conversation)?;
    let changed = state
        .messages
        .set_message_pinned(
            auth.user.id,
            conversation,
            parse_message_id(&message)?,
            true,
        )
        .await?;
    if changed {
        state.publish_pins(crate::PinEvent {
            conversation_id: conversation.as_uuid(),
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn unpin(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let conversation = parse_id(&conversation)?;
    let changed = state
        .messages
        .set_message_pinned(
            auth.user.id,
            conversation,
            parse_message_id(&message)?,
            false,
        )
        .await?;
    if changed {
        state.publish_pins(crate::PinEvent {
            conversation_id: conversation.as_uuid(),
        });
    }
    Ok(StatusCode::NO_CONTENT)
}
