//! Attachment metadata.

use std::collections::HashSet;

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{AttachmentRepository, DraftSlot},
};
use rustchat_domain::{
    attachment::Attachment,
    identity::{AttachmentId, ConversationId, MessageId, UserId},
};
use sqlx::{PgPool, Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use super::db_error;
use super::messages::authorize_draft;

#[derive(Clone)]
pub struct PgAttachmentRepository {
    pool: PgPool,
}

impl PgAttachmentRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

pub(super) fn attachment_from_row(row: &PgRow) -> Result<Attachment, AppError> {
    Ok(Attachment {
        id: AttachmentId::from_uuid(row.try_get("id").map_err(db_error)?),
        conversation_id: ConversationId::from_uuid(
            row.try_get("conversation_id").map_err(db_error)?,
        ),
        owner_id: UserId::from_uuid(row.try_get("owner_id").map_err(db_error)?),
        message_id: row
            .try_get::<Option<Uuid>, _>("message_id")
            .map_err(db_error)?
            .map(MessageId::from_uuid),
        file_name: row.try_get("file_name").map_err(db_error)?,
        media_type: row.try_get("media_type").map_err(db_error)?,
        byte_size: row.try_get("byte_size").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
    })
}

const ATTACHMENT_COLUMNS: &str =
    "id, conversation_id, owner_id, message_id, file_name, media_type, byte_size, created_at";

#[async_trait]
impl AttachmentRepository for PgAttachmentRepository {
    async fn reserve(
        &self,
        caller: UserId,
        conversation: ConversationId,
        id: AttachmentId,
        storage_key: &str,
        file_name: &str,
        declared_type: &str,
        byte_size: i64,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
        quota_bytes: i64,
        draft: Option<DraftSlot>,
    ) -> Result<(String, String), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: Option<Uuid> = sqlx::query_scalar("SELECT c.id FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $2 WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65))) FOR UPDATE OF c")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if allowed.is_none() {
            return Err(AppError::NotFound);
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(caller.as_uuid().to_string())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let used: i64 = sqlx::query_scalar("SELECT COALESCE(sum(byte_size), 0)::bigint FROM message_attachments WHERE owner_id = $1 AND (state = 'ready' OR (state = 'pending' AND expires_at > $2))")
            .bind(caller.as_uuid()).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
        if used.saturating_add(byte_size) > quota_bytes {
            return Err(AppError::AttachmentLimitExceeded);
        }
        let thread_root = draft.and_then(|slot| slot.thread_root);
        if draft.is_some() {
            authorize_draft(&mut tx, caller, conversation, thread_root).await?;
            let unsent: i64 = sqlx::query_scalar("SELECT count(*) FROM message_attachments WHERE owner_id = $1 AND conversation_id = $2 AND message_id IS NULL AND draft AND thread_root_id IS NOT DISTINCT FROM $3 AND state IN ('pending','ready') AND expires_at > $4")
                .bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(thread_root.map(|root| root.as_uuid())).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
            if unsent >= 10 {
                return Err(AppError::AttachmentLimitExceeded);
            }
        }
        let upload_key = format!("staging/{}/{}", caller.as_uuid(), id.as_uuid());
        sqlx::query("INSERT INTO message_attachments (id, conversation_id, owner_id, storage_key, upload_key, file_name, media_type, byte_size, state, created_at, expires_at, draft, thread_root_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'pending', $9, $10, $11, $12)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(storage_key).bind(&upload_key).bind(file_name).bind(declared_type).bind(byte_size).bind(now).bind(expires_at).bind(draft.is_some()).bind(thread_root.map(|root| root.as_uuid()))
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok((upload_key, storage_key.to_owned()))
    }

    async fn pending_upload(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String, i64), AppError> {
        let row = sqlx::query("SELECT a.upload_key, a.storage_key, a.byte_size FROM message_attachments a JOIN conversation_members cm ON cm.conversation_id = a.conversation_id AND cm.user_id = $2 WHERE a.id = $1 AND a.owner_id = $2 AND a.state = 'pending' AND a.expires_at > now() AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65)))")
            .bind(attachment.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok((
            row.try_get("upload_key").map_err(db_error)?,
            row.try_get("storage_key").map_err(db_error)?,
            row.try_get("byte_size").map_err(db_error)?,
        ))
    }

    async fn complete(
        &self,
        caller: UserId,
        attachment: AttachmentId,
        media_type: &str,
        actual_size: i64,
        now: OffsetDateTime,
        keep_until: OffsetDateTime,
    ) -> Result<Attachment, AppError> {
        let query = format!(
            "UPDATE message_attachments a SET state = 'ready', media_type = $3, expires_at = $6 WHERE a.id = $1 AND a.owner_id = $2 AND a.state = 'pending' AND a.expires_at > $4 AND a.byte_size = $5 AND EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = a.conversation_id AND cm.user_id = $2) AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65))) RETURNING {ATTACHMENT_COLUMNS}"
        );
        let row = sqlx::query(&query)
            .bind(attachment.as_uuid())
            .bind(caller.as_uuid())
            .bind(media_type)
            .bind(now)
            .bind(actual_size)
            .bind(keep_until)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        attachment_from_row(&row)
    }

    async fn for_download(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(Attachment, String), AppError> {
        let query = "SELECT a.id, a.conversation_id, a.owner_id, a.message_id, a.file_name, a.media_type, a.byte_size, a.created_at, a.storage_key FROM message_attachments a JOIN conversation_members cm ON cm.conversation_id = a.conversation_id AND cm.user_id = $2 JOIN messages m ON m.id = a.message_id AND m.conversation_id = a.conversation_id AND m.deleted_at IS NULL WHERE a.id = $1 AND a.state = 'ready' AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND NOT channel_has_permission($2, ch.id, 129))";
        let row = sqlx::query(query)
            .bind(attachment.as_uuid())
            .bind(caller.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        Ok((
            attachment_from_row(&row)?,
            row.try_get("storage_key").map_err(db_error)?,
        ))
    }

    async fn attach_to_message(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        attachments: &[AttachmentId],
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM messages m JOIN conversation_members cm ON cm.conversation_id = m.conversation_id AND cm.user_id = $3 WHERE m.id = $2 AND m.conversation_id = $1 AND m.sender_id = $3 AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = $1 AND (ch.read_only OR NOT channel_has_permission($3, ch.id, 65))))")
            .bind(conversation.as_uuid()).bind(message.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let existing_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM message_attachments WHERE message_id = $1")
                .bind(message.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        if existing_count + attachments.len() as i64 > 10 {
            return Err(AppError::InvalidAttachmentRequest);
        }
        let mut unique = HashSet::new();
        for id in attachments {
            if !unique.insert(id.as_uuid()) {
                return Err(AppError::InvalidAttachmentRequest);
            }
        }
        let updated = sqlx::query("UPDATE message_attachments a SET message_id = $1, position = linked.ordinality::smallint FROM unnest($2::uuid[]) WITH ORDINALITY AS linked(id, ordinality) WHERE a.id = linked.id AND a.conversation_id = $3 AND a.owner_id = $4 AND a.state = 'ready' AND a.message_id IS NULL AND a.expires_at > now()")
            .bind(message.as_uuid()).bind(attachments.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>()).bind(conversation.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        if updated.rows_affected() != attachments.len() as u64 {
            return Err(AppError::NotFound);
        }
        tx.commit().await.map_err(db_error)
    }

    async fn list_for_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<Attachment>, AppError> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query("SELECT a.id, a.conversation_id, a.owner_id, a.message_id, a.file_name, a.media_type, a.byte_size, a.created_at FROM message_attachments a JOIN conversation_members cm ON cm.conversation_id = a.conversation_id AND cm.user_id = $2 JOIN messages m ON m.id = a.message_id AND m.deleted_at IS NULL WHERE a.conversation_id = $1 AND a.message_id = ANY($3) AND a.state = 'ready' AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND NOT channel_has_permission($2, ch.id, 129)) ORDER BY a.message_id, a.position")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(messages.iter().map(MessageId::as_uuid).collect::<Vec<_>>()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(attachment_from_row).collect()
    }

    async fn draft_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        slot: DraftSlot,
        now: OffsetDateTime,
    ) -> Result<Vec<Attachment>, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        authorize_draft(&mut tx, caller, conversation, slot.thread_root).await?;
        let query = format!(
            "SELECT {ATTACHMENT_COLUMNS} FROM message_attachments WHERE owner_id = $1 AND conversation_id = $2 AND message_id IS NULL AND draft AND thread_root_id IS NOT DISTINCT FROM $3 AND state = 'ready' AND expires_at > $4 ORDER BY created_at, id LIMIT 10"
        );
        let rows = sqlx::query(&query)
            .bind(caller.as_uuid())
            .bind(conversation.as_uuid())
            .bind(slot.thread_root.map(|root| root.as_uuid()))
            .bind(now)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        rows.iter().map(attachment_from_row).collect()
    }

    async fn delete_unattached(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String), AppError> {
        let row = sqlx::query("DELETE FROM message_attachments WHERE id = $1 AND owner_id = $2 AND message_id IS NULL RETURNING upload_key, storage_key")
            .bind(attachment.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok((
            row.try_get("upload_key").map_err(db_error)?,
            row.try_get("storage_key").map_err(db_error)?,
        ))
    }

    async fn claim_expired_pending_uploads(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<rustchat_application::ports::ExpiredAttachmentUpload>, AppError> {
        let limit = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        // Claiming also expires the row, so a failed object delete is retried and
        // the file can never be sent in the meantime.
        let rows = sqlx::query("WITH candidates AS (SELECT u.id FROM message_attachments u WHERE u.message_id IS NULL AND ((u.state='pending' AND u.expires_at <= $1) OR (u.state='ready' AND (u.expires_at <= $1 OR NOT EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id=u.conversation_id AND cm.user_id=u.owner_id) OR EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id=u.conversation_id AND NOT channel_has_permission(u.owner_id,ch.id,1))))) ORDER BY u.expires_at,u.id FOR UPDATE OF u SKIP LOCKED LIMIT $2) UPDATE message_attachments a SET state='deleting', expires_at=LEAST(a.expires_at,$1) FROM candidates c WHERE a.id=c.id RETURNING a.id,a.upload_key,a.storage_key")
            .bind(now)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        rows.iter()
            .map(|row| {
                Ok(rustchat_application::ports::ExpiredAttachmentUpload {
                    id: AttachmentId::from_uuid(row.try_get("id").map_err(db_error)?),
                    upload_key: row.try_get("upload_key").map_err(db_error)?,
                    storage_key: row.try_get("storage_key").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn release_expired_pending_uploads(&self, ids: &[AttachmentId]) -> Result<(), AppError> {
        if ids.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE message_attachments SET state='pending' WHERE id=ANY($1) AND state='deleting'",
        )
        .bind(ids.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn purge_expired_pending_uploads(
        &self,
        ids: &[AttachmentId],
        now: OffsetDateTime,
    ) -> Result<u64, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        sqlx::query("DELETE FROM message_attachments WHERE id = ANY($1) AND state = 'deleting' AND expires_at <= $2")
            .bind(ids.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>())
            .bind(now)
            .execute(&self.pool)
            .await
            .map(|result| result.rows_affected())
            .map_err(db_error)
    }
}
