//! Threads, following and thread read state.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::MessagePage,
};
use sqlx::Row;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::MessageThreads;

use super::{PgMessageRepository, message_from_row};

#[async_trait]
impl MessageThreads for PgMessageRepository {
    async fn thread_inbox(
        &self,
        caller: UserId,
        before: Option<rustchat_application::ports::ThreadInboxCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::ThreadInboxPage, AppError> {
        use rustchat_application::ports::{ThreadInboxCursor, ThreadInboxItem, ThreadInboxPage};
        let rows = sqlx::query("WITH inbox AS (SELECT root.id, root.conversation_id, ch.community_id, COALESCE(ch.name, c.name, (SELECT string_agg(u.username, ', ' ORDER BY u.username) FROM conversation_members peers JOIN users u ON u.id=peers.user_id WHERE peers.conversation_id=c.id AND peers.user_id<>$1), 'Conversation') AS conversation_name, CASE WHEN root.deleted_at IS NOT NULL THEN 'Message deleted' WHEN EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=root.sender_id) OR (b.blocker_id=root.sender_id AND b.blocked_id=$1)) THEN 'Message unavailable' WHEN root.content='' THEN 'Attachment' ELSE left(regexp_replace(root.content, '\\s+', ' ', 'g'), 120) END AS preview, COALESCE(root.thread_last_reply_at,root.created_at) AS activity, (SELECT count(*) FROM messages r WHERE r.conversation_id=root.conversation_id AND r.thread_root_id=root.id AND r.sequence>tr.last_read_sequence AND r.deleted_at IS NULL AND r.sender_id IS DISTINCT FROM $1 AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=r.sender_id) OR (b.blocker_id=r.sender_id AND b.blocked_id=$1))) AS unread_count FROM thread_reads tr JOIN messages root ON root.id=tr.thread_root_id AND root.thread_root_id IS NULL JOIN conversations c ON c.id=root.conversation_id JOIN conversation_members cm ON cm.conversation_id=c.id AND cm.user_id=$1 LEFT JOIN community_channels ch ON ch.conversation_id=c.id WHERE tr.user_id=$1 AND tr.following AND (ch.id IS NULL OR (ch.channel_type IN ('text','forum') AND channel_has_permission($1,ch.id,129)))) SELECT * FROM inbox WHERE ($2::boolean IS NULL OR (unread_count>0,activity,id)<($2,$3,$4)) ORDER BY (unread_count>0) DESC,activity DESC,id DESC LIMIT $5")
            .bind(caller.as_uuid()).bind(before.map(|c| c.unread)).bind(before.map(|c| c.activity)).bind(before.map(|c| c.root.as_uuid())).bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)).fetch_all(&self.pool).await.map_err(db_error)?;
        let has_more = rows.len() > limit;
        let items = rows
            .iter()
            .take(limit)
            .map(|row| {
                Ok(ThreadInboxItem {
                    root: MessageId::from_uuid(row.try_get("id").map_err(db_error)?),
                    conversation: ConversationId::from_uuid(
                        row.try_get("conversation_id").map_err(db_error)?,
                    ),
                    community_id: row.try_get("community_id").map_err(db_error)?,
                    conversation_name: row.try_get("conversation_name").map_err(db_error)?,
                    preview: row.try_get("preview").map_err(db_error)?,
                    activity: row.try_get("activity").map_err(db_error)?,
                    unread_count: row.try_get("unread_count").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if has_more {
            items.last().map(|item| ThreadInboxCursor {
                unread: item.unread_count > 0,
                activity: item.activity,
                root: item.root,
            })
        } else {
            None
        };
        Ok(ThreadInboxPage { items, next_cursor })
    }

    async fn thread_notification_recipients(
        &self,
        message: MessageId,
    ) -> Result<Vec<UserId>, AppError> {
        let rows: Vec<Uuid> = sqlx::query_scalar(
            "SELECT recipient_id FROM notifications WHERE kind='thread_reply' AND message_id=$1",
        )
        .bind(message.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(rows.into_iter().map(UserId::from_uuid).collect())
    }

    async fn thread_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        before_sequence: Option<i64>,
        limit: usize,
    ) -> Result<rustchat_application::ports::ThreadPage, AppError> {
        let root_row = sqlx::query("SELECT m.id,m.conversation_id,m.sender_id,m.webhook_name,m.sequence,m.client_message_id,m.reply_to_message_id,m.thread_root_id,m.also_in_channel,m.thread_reply_count,m.thread_last_reply_at,m.content,m.created_at,m.edited_at,m.deleted_at,ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id=m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$3 WHERE m.id=$1 AND m.conversation_id=$2 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type IN ('text','forum') AND channel_has_permission($3,ch.id,129)))")
            .bind(root.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let rows = sqlx::query("SELECT m.id,m.conversation_id,m.sender_id,m.webhook_name,m.sequence,m.client_message_id,m.reply_to_message_id,m.thread_root_id,m.also_in_channel,m.thread_reply_count,m.thread_last_reply_at,m.content,m.created_at,m.edited_at,m.deleted_at,ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id=m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$3 WHERE m.thread_root_id=$1 AND m.conversation_id=$2 AND (ch.id IS NULL OR (ch.channel_type IN ('text','forum') AND channel_has_permission($3,ch.id,129))) AND ($4::bigint IS NULL OR m.sequence<$4) ORDER BY m.sequence DESC LIMIT $5")
            .bind(root.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(before_sequence).bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)).fetch_all(&self.pool).await.map_err(db_error)?;
        let mut replies = rows
            .iter()
            .map(message_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = replies.len() > limit;
        if has_more {
            replies.truncate(limit);
        }
        let next_before = if has_more {
            replies.last().map(|m| m.sequence)
        } else {
            None
        };
        let read_sequence = sqlx::query_scalar(
            "SELECT last_read_sequence FROM thread_reads WHERE user_id=$1 AND thread_root_id=$2 AND following",
        )
        .bind(caller.as_uuid())
        .bind(root.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        let following: bool = sqlx::query_scalar("SELECT COALESCE((SELECT following FROM thread_reads WHERE user_id=$1 AND thread_root_id=$2), (SELECT sender_id=$1 FROM messages WHERE id=$2), false)")
            .bind(caller.as_uuid()).bind(root.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        Ok(rustchat_application::ports::ThreadPage {
            following,
            root: message_from_row(&root_row)?,
            replies: MessagePage {
                messages: replies,
                next_before,
                next_after: None,
            },
            read_sequence,
        })
    }

    async fn thread_unread_counts(
        &self,
        caller: UserId,
        conversation: ConversationId,
        roots: &[MessageId],
    ) -> Result<Vec<(MessageId, i64)>, AppError> {
        let ids: Vec<Uuid> = roots.iter().map(|root| root.as_uuid()).collect();
        // Only the caller's own followed threads, and only replies by others
        // that are not deleted and not from someone the caller has blocked.
        let rows = sqlx::query("SELECT r.thread_root_id AS root, count(m.id) AS unread FROM thread_reads r JOIN messages m ON m.thread_root_id = r.thread_root_id AND m.sequence > r.last_read_sequence AND m.deleted_at IS NULL AND m.sender_id IS DISTINCT FROM $1 WHERE r.user_id = $1 AND r.following AND r.thread_root_id = ANY($2) AND m.conversation_id = $3 AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id = $1 AND b.blocked_id = m.sender_id) OR (b.blocker_id = m.sender_id AND b.blocked_id = $1)) AND EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = $3 AND cm.user_id = $1) GROUP BY r.thread_root_id HAVING count(m.id) > 0")
            .bind(caller.as_uuid()).bind(&ids).bind(conversation.as_uuid())
            .fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter()
            .map(|row| {
                Ok((
                    MessageId::from_uuid(row.try_get("root").map_err(db_error)?),
                    row.try_get("unread").map_err(db_error)?,
                ))
            })
            .collect()
    }

    async fn set_thread_following(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        following: bool,
    ) -> Result<(), AppError> {
        let changed = sqlx::query("INSERT INTO thread_reads(user_id,thread_root_id,following) SELECT $1,m.id,$4 FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$1 WHERE m.id=$2 AND m.conversation_id=$3 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type IN ('text','forum') AND channel_has_permission($1,ch.id,129))) ON CONFLICT(user_id,thread_root_id) DO UPDATE SET following=EXCLUDED.following, updated_at=now()")
            .bind(caller.as_uuid()).bind(root.as_uuid()).bind(conversation.as_uuid()).bind(following).execute(&self.pool).await.map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn mark_thread_read(
        &self,
        caller: UserId,
        conversation: ConversationId,
        root: MessageId,
        sequence: i64,
    ) -> Result<i64, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result: Option<i64> = sqlx::query_scalar("INSERT INTO thread_reads(user_id,thread_root_id,last_read_sequence,updated_at) SELECT $1,m.id,$4,now() FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$1 WHERE m.id=$2 AND m.conversation_id=$3 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type IN ('text','forum') AND channel_has_permission($1,ch.id,129))) AND (m.sender_id=$1 OR EXISTS(SELECT 1 FROM thread_reads t WHERE t.user_id=$1 AND t.thread_root_id=m.id)) AND $4>=0 AND $4<=COALESCE((SELECT max(sequence) FROM messages WHERE thread_root_id=m.id),0) ON CONFLICT(user_id,thread_root_id) DO UPDATE SET last_read_sequence=GREATEST(thread_reads.last_read_sequence,EXCLUDED.last_read_sequence),updated_at=now() RETURNING last_read_sequence")
            .bind(caller.as_uuid()).bind(root.as_uuid()).bind(conversation.as_uuid()).bind(sequence).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let result = result.ok_or(AppError::NotFound)?;
        sqlx::query("UPDATE notifications n SET read_at=COALESCE(n.read_at,now()) FROM messages m WHERE n.recipient_id=$1 AND n.kind='thread_reply' AND n.message_id=m.id AND m.thread_root_id=$2 AND m.sequence<=$3 AND n.read_at IS NULL")
            .bind(caller.as_uuid()).bind(root.as_uuid()).bind(result).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(result)
    }
}
