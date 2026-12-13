//! Forum posts, and the rules a forum channel adds to sending.

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{ForumCursor, ForumOrder, ForumPage, ForumPost, MessageForum},
};
use rustchat_domain::identity::{ChannelId, ConversationId, MessageId, UserId};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;

use super::{PgMessageRepository, append_message_update_event, message_from_row};

/// A forum channel ($2) the caller ($1) may read.
const READABLE_FORUM: &str = "SELECT ch.conversation_id, ch.community_id FROM community_channels ch WHERE ch.id = $2 AND ch.channel_type = 'forum' AND channel_has_permission($1, ch.id, 129)";

/// Posts of conversation $2 and what the caller ($1) may do to them. A deleted
/// post stays only while it holds replies; blocked authors are left out.
const POSTS: &str = "SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, \
    ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids, \
    p.title, p.closed_at IS NOT NULL AS closed, p.last_activity_at, \
    (channel_has_permission($1, ch.id, 256) OR (m.sender_id = $1 AND (p.closed_at IS NULL OR p.closed_by IS NOT DISTINCT FROM $1))) AS can_close \
    FROM forum_posts p JOIN messages m ON m.id = p.message_id JOIN community_channels ch ON ch.conversation_id = p.conversation_id \
    WHERE p.conversation_id = $2 AND (m.deleted_at IS NULL OR m.thread_reply_count > 0) \
    AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id = $1 AND b.blocked_id = m.sender_id) OR (b.blocker_id = m.sender_id AND b.blocked_id = $1))";

fn post_from_row(row: &PgRow) -> Result<ForumPost, AppError> {
    Ok(ForumPost {
        message: message_from_row(row)?,
        title: row.try_get("title").map_err(db_error)?,
        closed: row.try_get("closed").map_err(db_error)?,
        can_close: row.try_get("can_close").map_err(db_error)?,
        last_activity: row.try_get("last_activity_at").map_err(db_error)?,
    })
}

/// A post needs a title and only a forum takes one; a closed post takes no replies.
pub(super) async fn check_forum_rules(
    tx: &mut Transaction<'_, Postgres>,
    conversation: ConversationId,
    thread_root: Option<MessageId>,
    title: Option<&str>,
) -> Result<(), AppError> {
    let forum: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM community_channels WHERE conversation_id = $1 AND channel_type = 'forum')")
        .bind(conversation.as_uuid())
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
    let Some(root) = thread_root else {
        return match (forum, title) {
            (true, Some(_)) | (false, None) => Ok(()),
            _ => Err(AppError::InvalidPost),
        };
    };
    if title.is_some() {
        return Err(AppError::InvalidPost);
    }
    if !forum {
        return Ok(());
    }
    let closed: Option<bool> =
        sqlx::query_scalar("SELECT closed_at IS NOT NULL FROM forum_posts WHERE message_id = $1")
            .bind(root.as_uuid())
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?;
    match closed {
        None => Err(AppError::NotFound),
        Some(true) => Err(AppError::PostClosed),
        Some(false) => Ok(()),
    }
}

/// Stores a new post's title, or moves the replied-to post up the activity order.
pub(super) async fn record_forum_message(
    tx: &mut Transaction<'_, Postgres>,
    conversation: ConversationId,
    message: MessageId,
    thread_root: Option<MessageId>,
    title: Option<&str>,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    let query = match (thread_root, title) {
        (Some(root), _) => sqlx::query("UPDATE forum_posts SET last_activity_at = GREATEST(last_activity_at, $2) WHERE message_id = $1")
            .bind(root.as_uuid())
            .bind(now),
        (None, Some(title)) => sqlx::query("INSERT INTO forum_posts (message_id, conversation_id, title, created_at, last_activity_at) VALUES ($1, $2, $3, $4, $4)")
            .bind(message.as_uuid())
            .bind(conversation.as_uuid())
            .bind(title.to_owned())
            .bind(now),
        (None, None) => return Ok(()),
    };
    query.execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

impl PgMessageRepository {
    /// The conversation and community of a forum channel the caller may read.
    async fn readable_forum(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<(Uuid, Uuid), AppError> {
        let row = sqlx::query(READABLE_FORUM)
            .bind(caller.as_uuid())
            .bind(channel.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        Ok((
            row.try_get("conversation_id").map_err(db_error)?,
            row.try_get("community_id").map_err(db_error)?,
        ))
    }
}

async fn find_post<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    caller: UserId,
    conversation: Uuid,
    post: MessageId,
) -> Result<PgRow, AppError> {
    // Both parts are constants of this module.
    let sql = format!("{POSTS} AND p.message_id = $3");
    sqlx::query(&sql)
        .bind(caller.as_uuid())
        .bind(conversation)
        .bind(post.as_uuid())
        .fetch_optional(executor)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)
}

async fn store_closed(
    tx: &mut Transaction<'_, Postgres>,
    caller: UserId,
    post: MessageId,
    closed: bool,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    sqlx::query("UPDATE forum_posts SET closed_at = CASE WHEN $2 THEN $3::timestamptz END, closed_by = CASE WHEN $2 THEN $4::uuid END WHERE message_id = $1")
        .bind(post.as_uuid())
        .bind(closed)
        .bind(now)
        .bind(caller.as_uuid())
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

/// Acting on someone else's post is moderation, and is recorded.
async fn audit_closing(
    tx: &mut Transaction<'_, Postgres>,
    community: Uuid,
    caller: UserId,
    post: MessageId,
    closed: bool,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    let event = if closed {
        "forum.post_closed"
    } else {
        "forum.post_reopened"
    };
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,$4,jsonb_build_object('message_id',$5::uuid),$6)")
        .bind(Uuid::now_v7())
        .bind(community)
        .bind(caller.as_uuid())
        .bind(event)
        .bind(post.as_uuid())
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

#[async_trait]
impl MessageForum for PgMessageRepository {
    async fn forum_conversation(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<ConversationId, AppError> {
        let (conversation, _) = self.readable_forum(caller, channel).await?;
        Ok(ConversationId::from_uuid(conversation))
    }

    async fn forum_posts(
        &self,
        caller: UserId,
        channel: ChannelId,
        order: ForumOrder,
        before: Option<ForumCursor>,
        limit: usize,
    ) -> Result<ForumPage, AppError> {
        let (conversation, _) = self.readable_forum(caller, channel).await?;
        let column = match order {
            ForumOrder::Activity => "p.last_activity_at",
            ForumOrder::Newest => "p.created_at",
        };
        // The only interpolated parts are a constant and one of two column names.
        let sql = format!(
            "{POSTS} AND ($3::timestamptz IS NULL OR ({column}, p.message_id) < ($3, $4)) ORDER BY {column} DESC, p.message_id DESC LIMIT $5"
        );
        let rows = sqlx::query(&sql)
            .bind(caller.as_uuid())
            .bind(conversation)
            .bind(before.map(|cursor| cursor.at))
            .bind(before.map(|cursor| cursor.post.as_uuid()))
            .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        let posts = rows
            .iter()
            .take(limit)
            .map(post_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        let last = posts.last().filter(|_| rows.len() > limit);
        let next_cursor = last.map(|post| ForumCursor {
            at: match order {
                ForumOrder::Activity => post.last_activity,
                ForumOrder::Newest => post.message.created_at,
            },
            post: post.message.id,
        });
        Ok(ForumPage { posts, next_cursor })
    }

    async fn forum_post(
        &self,
        caller: UserId,
        channel: ChannelId,
        post: MessageId,
    ) -> Result<ForumPost, AppError> {
        let (conversation, _) = self.readable_forum(caller, channel).await?;
        let row = find_post(&self.pool, caller, conversation, post).await?;
        post_from_row(&row)
    }

    async fn set_post_closed(
        &self,
        caller: UserId,
        channel: ChannelId,
        post: MessageId,
        closed: bool,
    ) -> Result<(), AppError> {
        let (conversation, community) = self.readable_forum(caller, channel).await?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        // The lock sending takes, so no reply slips in while the post closes.
        sqlx::query("SELECT id FROM conversations WHERE id = $1 FOR UPDATE")
            .bind(conversation)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let row = find_post(&mut *tx, caller, conversation, post).await?;
        let found = post_from_row(&row)?;
        if !found.can_close {
            return Err(AppError::NotFound);
        }
        if found.closed == closed {
            return Ok(());
        }
        let now = OffsetDateTime::now_utc();
        store_closed(&mut tx, caller, post, closed, now).await?;
        if found.message.sender_id != Some(caller) {
            audit_closing(&mut tx, community, caller, post, closed, now).await?;
        }
        append_message_update_event(&mut tx, &row, "message.updated", now).await?;
        tx.commit().await.map_err(db_error)
    }
}
