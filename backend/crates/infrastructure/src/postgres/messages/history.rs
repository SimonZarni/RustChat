//! Reading history, search and shared files.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    conversation::ConversationKind,
    identity::{ConversationId, MessageId, UserId},
    message::MessagePage,
};
use sqlx::Row;
use uuid::Uuid;

use crate::postgres::attachments::attachment_from_row;
use crate::postgres::db_error;
use rustchat_application::ports::MessageHistory;

use super::{PgMessageRepository, authorize_draft, message_from_row};

#[async_trait]
impl MessageHistory for PgMessageRepository {
    async fn shared_files(
        &self,
        caller: UserId,
        conversation: ConversationId,
        category: &str,
        before: Option<(i64, Uuid)>,
        limit: usize,
    ) -> Result<rustchat_application::ports::SharedFilesPage, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        authorize_draft(&mut tx, caller, conversation, None).await?;
        let rows = sqlx::query("SELECT a.id,a.conversation_id,a.owner_id,a.message_id,a.file_name,a.media_type,a.byte_size,a.created_at,m.sequence AS message_sequence,m.thread_root_id FROM messages m JOIN message_attachments a ON a.message_id=m.id AND a.conversation_id=m.conversation_id WHERE m.conversation_id=$1 AND m.deleted_at IS NULL AND a.state='ready' AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$2 AND b.blocked_id=m.sender_id) OR (b.blocker_id=m.sender_id AND b.blocked_id=$2)) AND ($3='all' OR ($3='image' AND a.media_type LIKE 'image/%') OR ($3='pdf' AND a.media_type='application/pdf') OR ($3='text' AND a.media_type='text/plain')) AND ($4::bigint IS NULL OR (m.sequence,a.id)<($4,$5)) ORDER BY m.sequence DESC,a.id DESC LIMIT $6")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(category).bind(before.map(|v|v.0)).bind(before.map(|v|v.1)).bind((limit+1) as i64).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut files = Vec::with_capacity(rows.len());
        for row in &rows {
            files.push(rustchat_application::ports::SharedFile {
                attachment: attachment_from_row(row)?,
                message_sequence: row.try_get("message_sequence").map_err(db_error)?,
                thread_root_id: row
                    .try_get::<Option<Uuid>, _>("thread_root_id")
                    .map_err(db_error)?
                    .map(MessageId::from_uuid),
            });
        }
        let next_before = if files.len() > limit {
            files.pop();
            files
                .last()
                .map(|item| (item.message_sequence, item.attachment.id.as_uuid()))
        } else {
            None
        };
        let used_bytes: i64 = sqlx::query_scalar("SELECT COALESCE(sum(byte_size),0)::bigint FROM message_attachments WHERE owner_id=$1 AND (state='ready' OR (state='pending' AND expires_at>now()))")
            .bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rustchat_application::ports::SharedFilesPage {
            files,
            next_before,
            used_bytes,
        })
    }

    async fn search(
        &self,
        caller: UserId,
        query: rustchat_application::ports::MessageSearchQuery,
    ) -> Result<rustchat_application::ports::MessageSearchPage, AppError> {
        use rustchat_application::{
            ports::{MessageSearchCursor, MessageSearchHit, MessageSearchPage, SearchChannelInfo},
            search::{escape_like, snippet},
        };
        let take = i64::try_from(query.limit.saturating_add(1)).unwrap_or(i64::MAX);
        let pattern = format!("%{}%", escape_like(&query.text));
        // Access is exactly what message history enforces: the caller must be a
        // member of the conversation and, for community channels, still hold the
        // read permission. Deleted messages and senders the caller has a block
        // relationship with, in either direction, never match.
        let rows = sqlx::query("SELECT m.id, m.conversation_id, m.sequence, m.thread_root_id, m.sender_id, COALESCE(u.username, m.webhook_name) AS sender_username, m.content, m.created_at, m.edited_at, c.kind, c.name AS conversation_name, ch.id AS channel_id, ch.name AS channel_name, ch.community_id, cmn.name AS community_name FROM messages m JOIN conversation_members mem ON mem.conversation_id = m.conversation_id AND mem.user_id = $1 JOIN conversations c ON c.id = m.conversation_id LEFT JOIN users u ON u.id = m.sender_id LEFT JOIN community_channels ch ON ch.conversation_id = m.conversation_id LEFT JOIN communities cmn ON cmn.id = ch.community_id WHERE m.deleted_at IS NULL AND m.content ILIKE $2 ESCAPE '\\' AND (ch.id IS NULL OR channel_has_permission($1, ch.id, 129)) AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id = $1 AND b.blocked_id = m.sender_id) OR (b.blocker_id = m.sender_id AND b.blocked_id = $1)) AND ($3::uuid IS NULL OR m.conversation_id = $3) AND ($4::text IS NULL OR lower(u.username) = lower($4)) AND ($5::timestamptz IS NULL OR m.created_at >= $5) AND ($6::timestamptz IS NULL OR m.created_at < $6) AND ($7::timestamptz IS NULL OR (m.created_at, m.id) < ($7, $8)) AND ($10::boolean IS NULL OR (m.thread_root_id IS NOT NULL) = $10) AND ($11::uuid IS NULL OR m.thread_root_id = $11) ORDER BY m.created_at DESC, m.id DESC LIMIT $9")
            .bind(caller.as_uuid())
            .bind(&pattern)
            .bind(query.conversation.map(|id| id.as_uuid()))
            .bind(query.sender_username.as_deref())
            .bind(query.since)
            .bind(query.until)
            .bind(query.before.map(|cursor| cursor.created_at))
            .bind(query.before.map(|cursor| cursor.message.as_uuid()))
            .bind(take)
            .bind(query.thread_filter)
            .bind(query.thread_root.map(|id| id.as_uuid()))
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        let has_more = rows.len() > query.limit;
        let mut hits = Vec::with_capacity(rows.len().min(query.limit));
        for row in rows.iter().take(query.limit) {
            let content: String = row.try_get("content").map_err(db_error)?;
            let kind: String = row.try_get("kind").map_err(db_error)?;
            let channel_id: Option<Uuid> = row.try_get("channel_id").map_err(db_error)?;
            let channel = match channel_id {
                Some(channel_id) => Some(SearchChannelInfo {
                    channel_id,
                    channel_name: row.try_get("channel_name").map_err(db_error)?,
                    community_id: row.try_get("community_id").map_err(db_error)?,
                    community_name: row.try_get("community_name").map_err(db_error)?,
                }),
                None => None,
            };
            hits.push(MessageSearchHit {
                message_id: MessageId::from_uuid(row.try_get("id").map_err(db_error)?),
                conversation_id: ConversationId::from_uuid(
                    row.try_get("conversation_id").map_err(db_error)?,
                ),
                conversation_kind: if kind == "direct" {
                    ConversationKind::Direct
                } else {
                    ConversationKind::Group
                },
                conversation_name: row.try_get("conversation_name").map_err(db_error)?,
                channel,
                sequence: row.try_get("sequence").map_err(db_error)?,
                thread_root_id: row
                    .try_get::<Option<Uuid>, _>("thread_root_id")
                    .map_err(db_error)?
                    .map(MessageId::from_uuid),
                sender_id: row
                    .try_get::<Option<Uuid>, _>("sender_id")
                    .map_err(db_error)?
                    .map(UserId::from_uuid),
                sender_username: row.try_get("sender_username").map_err(db_error)?,
                created_at: row.try_get("created_at").map_err(db_error)?,
                edited_at: row.try_get("edited_at").map_err(db_error)?,
                snippet: snippet(&content, &query.text),
            });
        }
        let next_cursor = if has_more {
            hits.last().map(|hit| MessageSearchCursor {
                created_at: hit.created_at,
                message: hit.message_id,
            })
        } else {
            None
        };
        Ok(MessageSearchPage { hits, next_cursor })
    }

    async fn list_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        before_sequence: Option<i64>,
        after_sequence: Option<i64>,
        limit: usize,
    ) -> Result<MessagePage, AppError> {
        let take = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
        let (rows, is_after) = if let Some(after) = after_sequence {
            (sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m WHERE m.conversation_id = $1 AND (m.thread_root_id IS NULL OR m.also_in_channel) AND EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = m.conversation_id AND cm.user_id = $2) AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = m.conversation_id AND NOT channel_has_permission($2, ch.id, 129)) AND m.sequence > $3 ORDER BY m.sequence ASC LIMIT $4")
                .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(after).bind(take).fetch_all(&self.pool).await.map_err(db_error)?, true)
        } else {
            (sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m WHERE m.conversation_id = $1 AND (m.thread_root_id IS NULL OR m.also_in_channel) AND EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = m.conversation_id AND cm.user_id = $2) AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = m.conversation_id AND NOT channel_has_permission($2, ch.id, 129)) AND ($3::bigint IS NULL OR m.sequence < $3) ORDER BY m.sequence DESC LIMIT $4")
                .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(before_sequence).bind(take).fetch_all(&self.pool).await.map_err(db_error)?, false)
        };
        // An empty history and a non-member must have distinct outcomes only for members; check
        // membership separately so unknown conversations and non-members both remain 404.
        if rows.is_empty() {
            let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = $1 AND cm.user_id = $2 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = cm.conversation_id AND NOT channel_has_permission($2, ch.id, 129)))")
                .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
            if !allowed {
                return Err(AppError::NotFound);
            }
        }
        let mut messages = rows
            .iter()
            .map(message_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = messages.len() > limit;
        if has_more {
            messages.truncate(limit);
        }
        let cursor = if has_more {
            messages.last().map(|message| message.sequence)
        } else {
            None
        };
        Ok(MessagePage {
            messages,
            next_before: if is_after { None } else { cursor },
            next_after: if is_after { cursor } else { None },
        })
    }
}
