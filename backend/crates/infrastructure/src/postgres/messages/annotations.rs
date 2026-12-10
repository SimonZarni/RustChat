//! Reactions and pins.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::{Message, MessageReaction, ReactionEmoji, ReactionMutation},
};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::MessageAnnotations;

use super::{PgMessageRepository, message_from_row};

#[async_trait]
impl MessageAnnotations for PgMessageRepository {
    async fn pinned_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<Message>, AppError> {
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id=$1 AND cm.user_id=$2 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id=cm.conversation_id AND NOT channel_has_permission($2,ch.id,129)))")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id=m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM pinned_messages p JOIN messages m ON m.id=p.message_id AND m.conversation_id=p.conversation_id WHERE p.conversation_id=$1 AND m.deleted_at IS NULL AND EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id=m.conversation_id AND cm.user_id=$2 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id=cm.conversation_id AND NOT channel_has_permission($2,ch.id,129))) AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$2 AND b.blocked_id=m.sender_id) OR (b.blocker_id=m.sender_id AND b.blocked_id=$2)) ORDER BY p.pinned_at DESC,p.message_id DESC LIMIT 50")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(message_from_row).collect()
    }

    async fn set_message_pinned(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        pinned: bool,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed = sqlx::query("SELECT c.id FROM conversations c JOIN conversation_members cm ON cm.conversation_id=c.id AND cm.user_id=$2 WHERE c.id=$1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id=c.id AND NOT channel_has_permission($2,ch.id,385)) FOR NO KEY UPDATE OF c")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if allowed.is_none() {
            return Err(AppError::NotFound);
        }
        let target = sqlx::query("SELECT m.id FROM messages m WHERE m.id=$1 AND m.conversation_id=$2 AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$3 AND b.blocked_id=m.sender_id) OR (b.blocker_id=m.sender_id AND b.blocked_id=$3)) FOR UPDATE OF m")
            .bind(message.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if target.is_none() {
            return Err(AppError::NotFound);
        }
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pinned_messages WHERE conversation_id=$1 AND message_id=$2)")
            .bind(conversation.as_uuid()).bind(message.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if exists == pinned {
            tx.commit().await.map_err(db_error)?;
            return Ok(false);
        }
        if pinned {
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM pinned_messages WHERE conversation_id=$1")
                    .bind(conversation.as_uuid())
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db_error)?;
            if count >= 50 {
                return Err(AppError::PinnedMessageLimit);
            }
            sqlx::query("INSERT INTO pinned_messages(conversation_id,message_id,pinned_by) VALUES($1,$2,$3)")
                .bind(conversation.as_uuid()).bind(message.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        } else {
            sqlx::query("DELETE FROM pinned_messages WHERE conversation_id=$1 AND message_id=$2")
                .bind(conversation.as_uuid())
                .bind(message.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) SELECT $1,ch.community_id,$2,$3,jsonb_build_object('channel_id',ch.id,'message_id',$4::uuid),now() FROM community_channels ch WHERE ch.conversation_id=$5")
            .bind(Uuid::now_v7()).bind(caller.as_uuid()).bind(if pinned { "message.pinned" } else { "message.unpinned" }).bind(message.as_uuid()).bind(conversation.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }

    async fn list_reactions(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<MessageReaction>, AppError> {
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = $1 AND cm.user_id = $2 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = cm.conversation_id AND NOT channel_has_permission($2, ch.id, 129)))")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let message_ids = messages
            .iter()
            .map(|message| message.as_uuid())
            .collect::<Vec<_>>();
        let rows = sqlx::query("SELECT r.message_id, r.emoji, COUNT(*)::bigint AS count, BOOL_OR(r.user_id = $1) AS reacted_by_me FROM message_reactions r JOIN messages m ON m.id = r.message_id AND m.conversation_id = r.conversation_id WHERE r.conversation_id = $2 AND r.message_id = ANY($3) AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = m.conversation_id AND NOT channel_has_permission($1, ch.id, 129)) GROUP BY r.message_id, r.emoji ORDER BY r.message_id, r.emoji")
            .bind(caller.as_uuid())
            .bind(conversation.as_uuid())
            .bind(message_ids)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        rows.iter()
            .map(|row| {
                Ok(MessageReaction {
                    message_id: MessageId::from_uuid(row.try_get("message_id").map_err(db_error)?),
                    emoji: row.try_get("emoji").map_err(db_error)?,
                    count: row.try_get("count").map_err(db_error)?,
                    reacted_by_me: row.try_get("reacted_by_me").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn set_reaction(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        emoji: ReactionEmoji,
        added: bool,
        now: OffsetDateTime,
    ) -> Result<ReactionMutation, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT m.sequence FROM messages m JOIN conversation_members cm ON cm.conversation_id = m.conversation_id AND cm.user_id = $1 WHERE m.id = $2 AND m.conversation_id = $3 AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = m.conversation_id AND NOT channel_has_permission($1, ch.id, 129)) FOR UPDATE OF m")
            .bind(caller.as_uuid())
            .bind(message.as_uuid())
            .bind(conversation.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let sequence: i64 = row.try_get("sequence").map_err(db_error)?;
        let changed = if added {
            sqlx::query("INSERT INTO message_reactions (conversation_id, message_id, user_id, emoji, created_at) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (message_id, user_id, emoji) DO NOTHING")
                .bind(conversation.as_uuid())
                .bind(message.as_uuid())
                .bind(caller.as_uuid())
                .bind(emoji.as_str())
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?
                .rows_affected() > 0
        } else {
            sqlx::query("DELETE FROM message_reactions WHERE conversation_id = $1 AND message_id = $2 AND user_id = $3 AND emoji = $4")
                .bind(conversation.as_uuid())
                .bind(message.as_uuid())
                .bind(caller.as_uuid())
                .bind(emoji.as_str())
                .execute(&mut *tx)
                .await
                .map_err(db_error)?
                .rows_affected() > 0
        };
        let rows = sqlx::query("SELECT message_id, emoji, COUNT(*)::bigint AS count, BOOL_OR(user_id = $1) AS reacted_by_me FROM message_reactions WHERE conversation_id = $2 AND message_id = $3 GROUP BY message_id, emoji ORDER BY emoji")
            .bind(caller.as_uuid())
            .bind(conversation.as_uuid())
            .bind(message.as_uuid())
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        let reactions = rows
            .iter()
            .map(|row| {
                Ok(MessageReaction {
                    message_id: MessageId::from_uuid(row.try_get("message_id").map_err(db_error)?),
                    emoji: row.try_get("emoji").map_err(db_error)?,
                    count: row.try_get("count").map_err(db_error)?,
                    reacted_by_me: row.try_get("reacted_by_me").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        tx.commit().await.map_err(db_error)?;
        Ok(ReactionMutation {
            sequence,
            changed,
            reactions,
        })
    }
}
