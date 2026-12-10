//! Synchronized drafts.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::identity::{ConversationId, MessageId, UserId};
use sqlx::Row;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::MessageDrafts;

use super::{PgMessageRepository, authorize_draft};

#[async_trait]
impl MessageDrafts for PgMessageRepository {
    async fn get_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
    ) -> Result<Option<rustchat_application::ports::MessageDraft>, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        authorize_draft(&mut tx, caller, conversation, root).await?;
        let row = sqlx::query("SELECT d.content,d.revision,d.reply_to_message_id,d.operation_id,(SELECT CASE WHEN m.content='' THEN 'Attachment' ELSE left(m.content,120) END FROM messages m WHERE m.id=d.reply_to_message_id AND m.conversation_id=d.conversation_id AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$2 AND b.blocked_id=m.sender_id) OR (b.blocker_id=m.sender_id AND b.blocked_id=$2))) AS reply_to_preview FROM message_drafts d WHERE d.conversation_id=$1 AND d.user_id=$2 AND d.thread_root_id IS NOT DISTINCT FROM $3")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(root.map(|id| id.as_uuid())).fetch_optional(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        row.map(|r| {
            Ok(rustchat_application::ports::MessageDraft {
                content: r.try_get("content").map_err(db_error)?,
                revision: r.try_get("revision").map_err(db_error)?,
                reply_to_message_id: r
                    .try_get::<Option<Uuid>, _>("reply_to_message_id")
                    .map_err(db_error)?
                    .map(MessageId::from_uuid),
                reply_to_preview: r.try_get("reply_to_preview").map_err(db_error)?,
                operation_id: r.try_get("operation_id").map_err(db_error)?,
            })
        })
        .transpose()
    }

    #[allow(clippy::too_many_arguments)] // One revision-checked write, including its quote target.
    async fn save_draft(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: Option<MessageId>,
        content: String,
        reply_to_message_id: Option<MessageId>,
        revision: i64,
        operation: Uuid,
    ) -> Result<rustchat_application::ports::MessageDraft, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        authorize_draft(&mut tx, caller, conversation, root).await?;
        if let Some(reply) = reply_to_message_id {
            let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages m WHERE m.id=$1 AND m.conversation_id=$2 AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$3 AND b.blocked_id=m.sender_id) OR (b.blocker_id=m.sender_id AND b.blocked_id=$3)))")
                .bind(reply.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !valid {
                return Err(AppError::NotFound);
            }
        }
        let current = sqlx::query("SELECT content,revision,operation_id,reply_to_message_id FROM message_drafts WHERE conversation_id=$1 AND user_id=$2 AND thread_root_id IS NOT DISTINCT FROM $3 FOR UPDATE")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(root.map(|id| id.as_uuid())).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let needs_slot;
        if let Some(ref row) = current {
            let old_operation: Uuid = row.try_get("operation_id").map_err(db_error)?;
            let old_content: String = row.try_get("content").map_err(db_error)?;
            let old_revision: i64 = row.try_get("revision").map_err(db_error)?;
            let old_reply: Option<Uuid> = row.try_get("reply_to_message_id").map_err(db_error)?;
            if old_operation == operation {
                if old_content != content || old_reply != reply_to_message_id.map(|id| id.as_uuid())
                {
                    return Err(AppError::DraftConflict);
                }
                tx.commit().await.map_err(db_error)?;
                return Ok(rustchat_application::ports::MessageDraft {
                    content: old_content,
                    revision: old_revision,
                    reply_to_message_id,
                    reply_to_preview: None,
                    operation_id: operation,
                });
            }
            if old_revision != revision {
                return Err(AppError::DraftConflict);
            }
            needs_slot = old_content.is_empty()
                && old_reply.is_none()
                && (!content.is_empty() || reply_to_message_id.is_some());
        } else {
            if revision != 0 {
                return Err(AppError::DraftConflict);
            }
            needs_slot = !content.is_empty() || reply_to_message_id.is_some();
        }
        if needs_slot {
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM message_drafts WHERE conversation_id=$1 AND user_id=$2 AND (content<>'' OR reply_to_message_id IS NOT NULL)",
            )
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            if count >= 1000 {
                return Err(AppError::DraftLimit);
            }
        }
        let row = sqlx::query("INSERT INTO message_drafts(conversation_id,user_id,thread_root_id,content,revision,operation_id,reply_to_message_id) VALUES($1,$2,$3,$4,1,$5,$6) ON CONFLICT (conversation_id,user_id,thread_root_id) DO UPDATE SET content=EXCLUDED.content,revision=message_drafts.revision+1,operation_id=EXCLUDED.operation_id,reply_to_message_id=EXCLUDED.reply_to_message_id,updated_at=now() RETURNING revision")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(root.map(|id| id.as_uuid())).bind(&content).bind(operation).bind(reply_to_message_id.map(|id| id.as_uuid())).fetch_one(&mut *tx).await.map_err(db_error)?;
        let revision = row.try_get("revision").map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rustchat_application::ports::MessageDraft {
            content,
            revision,
            reply_to_message_id,
            reply_to_preview: None,
            operation_id: operation,
        })
    }
}
