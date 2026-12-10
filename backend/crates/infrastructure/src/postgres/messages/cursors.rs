//! Read and delivery cursors.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    identity::{ConversationId, UserId},
    message::{DeliveryCursor, ReadCursor},
};
use sqlx::Row;
use time::OffsetDateTime;

use crate::postgres::db_error;
use rustchat_application::ports::MessageCursors;

use super::PgMessageRepository;

#[async_trait]
impl MessageCursors for PgMessageRepository {
    async fn advance_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT c.last_sequence FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $2 WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND NOT channel_has_permission($2, ch.id, 129)) FOR UPDATE OF c")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let last_sequence: i64 = row.try_get("last_sequence").map_err(db_error)?;
        if sequence < 0 || sequence > last_sequence {
            return Err(AppError::InvalidReadCursor);
        }
        let row = sqlx::query("INSERT INTO read_cursors (conversation_id, user_id, sequence, updated_at) VALUES ($1, $2, $3, $4) ON CONFLICT (conversation_id, user_id) DO UPDATE SET sequence = GREATEST(read_cursors.sequence, EXCLUDED.sequence), updated_at = CASE WHEN EXCLUDED.sequence > read_cursors.sequence THEN EXCLUDED.updated_at ELSE read_cursors.updated_at END RETURNING user_id, sequence, updated_at")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .bind(sequence)
            .bind(now)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let effective_sequence: i64 = row.try_get("sequence").map_err(db_error)?;
        sqlx::query("UPDATE notifications n SET read_at=COALESCE(n.read_at,$4) FROM messages m WHERE n.recipient_id=$1 AND n.message_id=m.id AND m.conversation_id=$2 AND m.sequence<=$3 AND m.thread_root_id IS NULL AND n.read_at IS NULL")
            .bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(effective_sequence).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(ReadCursor {
            user_id: UserId::from_uuid(row.try_get("user_id").map_err(db_error)?),
            sequence: row.try_get("sequence").map_err(db_error)?,
            updated_at: row.try_get("updated_at").map_err(db_error)?,
        })
    }

    async fn rewind_read_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<ReadCursor, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT c.last_sequence FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $2 WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND NOT channel_has_permission($2, ch.id, 129)) FOR UPDATE OF c")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let last_sequence: i64 = row.try_get("last_sequence").map_err(db_error)?;
        if sequence < 0 || sequence > last_sequence {
            return Err(AppError::InvalidReadCursor);
        }
        let row = sqlx::query("INSERT INTO read_cursors (conversation_id, user_id, sequence, updated_at) VALUES ($1, $2, $3, $4) ON CONFLICT (conversation_id, user_id) DO UPDATE SET sequence = LEAST(read_cursors.sequence, EXCLUDED.sequence), updated_at = CASE WHEN EXCLUDED.sequence < read_cursors.sequence THEN EXCLUDED.updated_at ELSE read_cursors.updated_at END RETURNING user_id, sequence, updated_at")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .bind(sequence)
            .bind(now)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(ReadCursor {
            user_id: UserId::from_uuid(row.try_get("user_id").map_err(db_error)?),
            sequence: row.try_get("sequence").map_err(db_error)?,
            updated_at: row.try_get("updated_at").map_err(db_error)?,
        })
    }

    async fn read_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<ReadCursor>, AppError> {
        let rows = sqlx::query("SELECT cm.user_id, COALESCE(rc.sequence, 0)::bigint AS sequence, COALESCE(rc.updated_at, c.created_at) AS updated_at FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id LEFT JOIN read_cursors rc ON rc.conversation_id = cm.conversation_id AND rc.user_id = cm.user_id WHERE c.id = $1 AND EXISTS (SELECT 1 FROM conversation_members own WHERE own.conversation_id = c.id AND own.user_id = $2) AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND NOT channel_has_permission($2, ch.id, 129)) AND (NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id) OR channel_has_permission(cm.user_id, (SELECT ch.id FROM community_channels ch WHERE ch.conversation_id = c.id), 129)) ORDER BY cm.user_id")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        if rows.is_empty() {
            return Err(AppError::NotFound);
        }
        rows.iter()
            .map(|row| {
                Ok(ReadCursor {
                    user_id: UserId::from_uuid(row.try_get("user_id").map_err(db_error)?),
                    sequence: row.try_get("sequence").map_err(db_error)?,
                    updated_at: row.try_get("updated_at").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn advance_delivery_cursor(
        &self,
        caller: UserId,
        conversation: ConversationId,
        sequence: i64,
        now: OffsetDateTime,
    ) -> Result<DeliveryCursor, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT c.last_sequence FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $2 WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND NOT channel_has_permission($2, ch.id, 129)) FOR UPDATE OF c")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let last_sequence: i64 = row.try_get("last_sequence").map_err(db_error)?;
        if sequence > last_sequence {
            return Err(AppError::InvalidDeliveryCursor);
        }
        let inserted_or_advanced = sqlx::query("INSERT INTO delivery_cursors (conversation_id, user_id, sequence, updated_at) VALUES ($1, $2, $3, $4) ON CONFLICT (conversation_id, user_id) DO UPDATE SET sequence = EXCLUDED.sequence, updated_at = EXCLUDED.updated_at WHERE delivery_cursors.sequence < EXCLUDED.sequence RETURNING user_id, sequence, updated_at")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .bind(sequence)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
        let advanced = inserted_or_advanced.is_some() && sequence > 0;
        let row = match inserted_or_advanced {
            Some(row) => row,
            None => sqlx::query("SELECT user_id, sequence, updated_at FROM delivery_cursors WHERE conversation_id = $1 AND user_id = $2")
                .bind(conversation.as_uuid())
                .bind(caller.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?,
        };
        tx.commit().await.map_err(db_error)?;
        Ok(DeliveryCursor {
            user_id: UserId::from_uuid(row.try_get("user_id").map_err(db_error)?),
            sequence: row.try_get("sequence").map_err(db_error)?,
            updated_at: row.try_get("updated_at").map_err(db_error)?,
            advanced,
        })
    }

    async fn delivery_cursors_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<DeliveryCursor>, AppError> {
        let rows = sqlx::query("SELECT cm.user_id, COALESCE(dc.sequence, 0)::bigint AS sequence, COALESCE(dc.updated_at, c.created_at) AS updated_at FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id LEFT JOIN delivery_cursors dc ON dc.conversation_id = cm.conversation_id AND dc.user_id = cm.user_id WHERE c.id = $1 AND EXISTS (SELECT 1 FROM conversation_members own WHERE own.conversation_id = c.id AND own.user_id = $2) AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND NOT channel_has_permission($2, ch.id, 129)) AND (NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id) OR channel_has_permission(cm.user_id, (SELECT ch.id FROM community_channels ch WHERE ch.conversation_id = c.id), 129)) ORDER BY cm.user_id")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        if rows.is_empty() {
            return Err(AppError::NotFound);
        }
        rows.iter()
            .map(|row| {
                Ok(DeliveryCursor {
                    user_id: UserId::from_uuid(row.try_get("user_id").map_err(db_error)?),
                    sequence: row.try_get("sequence").map_err(db_error)?,
                    updated_at: row.try_get("updated_at").map_err(db_error)?,
                    advanced: false,
                })
            })
            .collect()
    }
}
