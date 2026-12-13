//! Sending, editing and deleting messages.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rustchat_domain::identity::{ConversationId, MessageId, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{ApiJson, AuthUser},
};

use super::{MessageDto, parse_id, parse_message_id};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendMessage {
    client_message_id: Uuid,
    expected_user_id: Option<Uuid>,
    reply_to_message_id: Option<Uuid>,
    thread_root_id: Option<Uuid>,
    #[serde(default)]
    also_in_channel: bool,
    content: String,
    draft_revision: Option<i64>,
    draft_content: Option<String>,
    #[serde(default)]
    attachment_ids: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct MessageEnvelope {
    message: MessageDto,
}

pub async fn send(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(raw): Path<String>,
    ApiJson(body): ApiJson<SendMessage>,
) -> Result<(StatusCode, Json<MessageEnvelope>), ApiError> {
    if body
        .expected_user_id
        .is_some_and(|id| id != auth.user.id.as_uuid())
    {
        return Err(rustchat_application::error::AppError::NotFound.into());
    }
    let conversation_id = parse_id(&raw)?;
    let attachments = body
        .attachment_ids
        .into_iter()
        .map(rustchat_domain::identity::AttachmentId::from_uuid)
        .collect::<Vec<_>>();
    if body.also_in_channel && body.thread_root_id.is_none() {
        return Err(ApiError::BadRequest(StatusCode::UNPROCESSABLE_ENTITY));
    }
    let draft_clear = match (body.draft_revision, body.draft_content) {
        (None, None) => None,
        (Some(revision), Some(content))
            if revision > 0
                && content.len() <= 16000
                && content.chars().count() <= 4000
                && !content.contains('\0') =>
        {
            Some(rustchat_application::ports::DraftClear { revision, content })
        }
        _ => return Err(rustchat_application::error::AppError::InvalidDraft.into()),
    };
    let content = rustchat_domain::message::MessageContent::parse_with_attachments(
        body.content,
        !attachments.is_empty(),
    )
    .map_err(rustchat_application::error::AppError::from)?;
    let message = state
        .messages
        .send_thread_message(rustchat_application::ports::ThreadMessageRequest {
            caller: auth.user.id,
            conversation: conversation_id,
            client_message_id: MessageId::from_uuid(body.client_message_id),
            reply_to_message_id: body.reply_to_message_id.map(MessageId::from_uuid),
            thread_root_id: body.thread_root_id.map(MessageId::from_uuid),
            also_in_channel: body.also_in_channel,
            post_title: None,
            content,
            attachments,
            draft_clear,
        })
        .await?;
    publish_sent(&state, auth.user.id, conversation_id, &message).await?;
    let mut message_dto = MessageDto::from(message.clone());
    if let Some(attachments) = &state.attachments {
        message_dto.attachments = attachments
            .list_for_messages(auth.user.id, conversation_id, &[message.id])
            .await?
            .into_iter()
            .map(Into::into)
            .collect();
    }
    Ok((
        StatusCode::CREATED,
        Json(MessageEnvelope {
            message: message_dto,
        }),
    ))
}

/// Notifies whoever a new message concerns.
pub(super) async fn publish_sent(
    state: &AppState,
    sender: UserId,
    conversation_id: ConversationId,
    message: &rustchat_domain::message::Message,
) -> Result<(), ApiError> {
    if let Ok(conversation) = state.conversations.get(sender, conversation_id).await
        && matches!(
            conversation.kind,
            rustchat_domain::conversation::ConversationKind::Direct
        )
        && let Some(recipient) = conversation
            .members
            .iter()
            .find(|member| **member != sender)
    {
        state.publish_notification(crate::NotificationEvent {
            event_id: message.id.as_uuid(),
            recipient_id: recipient.as_uuid(),
            kind: "direct_message".to_owned(),
            occurred_at: message.created_at,
        });
    }
    publish_list_change(state, sender, message, true).await;
    if message.thread_root_id.is_some() {
        for recipient in state
            .messages
            .thread_notification_recipients(message.id)
            .await?
        {
            state.publish_notification(crate::NotificationEvent {
                event_id: message.id.as_uuid(),
                recipient_id: recipient.as_uuid(),
                kind: "thread_reply".to_owned(),
                occurred_at: message.created_at,
            });
        }
    }
    for recipient in &message.mentioned_user_ids {
        if message.thread_root_id.is_some() {
            break;
        }
        if *recipient != sender
            && state
                .conversations
                .share_conversation(sender, *recipient)
                .await
                .unwrap_or(false)
        {
            state.publish_notification(crate::NotificationEvent {
                event_id: message.id.as_uuid(),
                recipient_id: recipient.as_uuid(),
                kind: "mention".to_owned(),
                occurred_at: message.created_at,
            });
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditMessage {
    content: String,
}

async fn publish_list_change(
    state: &AppState,
    actor: UserId,
    message: &rustchat_domain::message::Message,
    group_only: bool,
) {
    if message.thread_root_id.is_some() && !message.also_in_channel {
        return;
    }
    if let Ok(recipients) = state
        .conversations
        .private_activity_members(actor, message.conversation_id, group_only)
        .await
    {
        for recipient in recipients {
            state.publish_conversation_activity(crate::NotificationEvent {
                event_id: Uuid::now_v7(),
                recipient_id: recipient.as_uuid(),
                kind: "conversation_activity".to_owned(),
                occurred_at: time::OffsetDateTime::now_utc(),
            });
        }
    }
}

pub async fn edit(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
    ApiJson(body): ApiJson<EditMessage>,
) -> Result<Json<MessageEnvelope>, ApiError> {
    let updated = state
        .messages
        .edit(
            auth.user.id,
            parse_id(&conversation)?,
            parse_message_id(&message)?,
            body.content,
        )
        .await?;
    state.publish_message(&updated);
    state.publish_pins(crate::PinEvent {
        conversation_id: updated.conversation_id.as_uuid(),
    });
    publish_list_change(&state, auth.user.id, &updated, false).await;
    Ok(Json(MessageEnvelope {
        message: updated.into(),
    }))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((conversation, message)): Path<(String, String)>,
) -> Result<Json<MessageEnvelope>, ApiError> {
    let deleted = state
        .messages
        .delete(
            auth.user.id,
            parse_id(&conversation)?,
            parse_message_id(&message)?,
        )
        .await?;
    state.publish_message(&deleted);
    state.publish_pins(crate::PinEvent {
        conversation_id: deleted.conversation_id.as_uuid(),
    });
    publish_list_change(&state, auth.user.id, &deleted, false).await;
    Ok(Json(MessageEnvelope {
        message: deleted.into(),
    }))
}
