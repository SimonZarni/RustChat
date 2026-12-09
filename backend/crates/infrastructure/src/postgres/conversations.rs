//! Direct and group conversations.

use async_trait::async_trait;
use rustchat_application::{error::AppError, ports::ConversationRepository};
use rustchat_domain::{
    conversation::{Conversation, ConversationKind, ConversationName},
    identity::{ConversationId, User, UserId},
};
use sqlx::{PgPool, Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{
    db_error,
    rows::{conversation_members, user_from},
};

#[derive(Clone)]
pub struct PgConversationRepository {
    pool: PgPool,
}

impl PgConversationRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// The stored name, if any. A CHECK constraint keeps stored names valid, so one that
/// no longer parses is treated as unset instead of failing the whole read.
fn conversation_name(row: &PgRow) -> Result<Option<ConversationName>, AppError> {
    let stored: Option<String> = row.try_get("name").map_err(db_error)?;
    Ok(stored.and_then(|value| ConversationName::parse(&value).ok()))
}

async fn conversation_by_id(pool: &PgPool, id: Uuid) -> Result<Conversation, AppError> {
    let row = sqlx::query(
        "SELECT id, kind, name, created_by, created_at FROM conversations WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_error)?
    .ok_or(AppError::NotFound)?;
    let kind: String = row.try_get("kind").map_err(db_error)?;
    let conversation = Conversation {
        id: ConversationId::from_uuid(row.try_get("id").map_err(db_error)?),
        kind: if kind == "direct" {
            ConversationKind::Direct
        } else {
            ConversationKind::Group
        },
        name: conversation_name(&row)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db_error)?),
        created_at: row.try_get("created_at").map_err(db_error)?,
        members: conversation_members(pool, id).await?,
    };
    Ok(conversation)
}

#[async_trait]
impl ConversationRepository for PgConversationRepository {
    async fn private_activity_members(
        &self,
        caller: UserId,
        conversation: ConversationId,
        group_only: bool,
    ) -> Result<Vec<UserId>, AppError> {
        let ids: Vec<Uuid> = sqlx::query_scalar("SELECT members.user_id FROM conversation_members members JOIN conversations c ON c.id=members.conversation_id WHERE c.id=$1 AND ($3=false OR c.kind='group') AND NOT EXISTS(SELECT 1 FROM community_channels ch WHERE ch.conversation_id=c.id) AND EXISTS(SELECT 1 FROM conversation_members access WHERE access.conversation_id=c.id AND access.user_id=$2)")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(group_only).fetch_all(&self.pool).await.map_err(db_error)?;
        Ok(ids.into_iter().map(UserId::from_uuid).collect())
    }
    async fn create_or_get_direct(
        &self,
        caller: UserId,
        target: UserId,
    ) -> Result<Conversation, AppError> {
        let blocked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (blocker_id=$1 AND blocked_id=$2) OR (blocker_id=$2 AND blocked_id=$1))")
            .bind(caller.as_uuid()).bind(target.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if blocked {
            return Err(AppError::NotFound);
        }
        let a = caller.as_uuid();
        let b = target.as_uuid();
        let (low, high) = if a < b { (a, b) } else { (b, a) };
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("INSERT INTO conversations (id, kind, created_by, created_at, direct_user_low, direct_user_high) VALUES ($1, 'direct', $2, $3, $4, $5) ON CONFLICT (direct_user_low, direct_user_high) DO NOTHING")
            .bind(Uuid::now_v7()).bind(a).bind(OffsetDateTime::now_utc()).bind(low).bind(high)
            .execute(&mut *tx).await.map_err(db_error)?;
        let id: Uuid = sqlx::query_scalar(
            "SELECT id FROM conversations WHERE direct_user_low = $1 AND direct_user_high = $2",
        )
        .bind(low)
        .bind(high)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let raw_now = OffsetDateTime::now_utc();
        let now = raw_now
            .replace_nanosecond(raw_now.nanosecond() / 1000 * 1000)
            .unwrap_or(raw_now);
        sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) VALUES ($1, $2, $3), ($1, $4, $3) ON CONFLICT DO NOTHING")
            .bind(id).bind(low).bind(now).bind(high).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        conversation_by_id(&self.pool, id).await
    }

    async fn create_group(
        &self,
        creator: UserId,
        name: Option<ConversationName>,
        members: Vec<UserId>,
        max_members: usize,
    ) -> Result<Conversation, AppError> {
        if members.len() < 2 || members.len() > max_members {
            return Err(AppError::ConversationMemberLimit);
        }
        let id = Uuid::now_v7();
        let now = OffsetDateTime::now_utc();
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let member_ids: Vec<Uuid> = members.iter().map(|m| m.as_uuid()).collect();
        let blocked_pair: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_blocks WHERE blocker_id=ANY($1) AND blocked_id=ANY($1))")
            .bind(&member_ids).fetch_one(&mut *tx).await.map_err(db_error)?;
        if blocked_pair {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO conversations (id, kind, name, created_by, created_at) VALUES ($1, 'group', $2, $3, $4)")
            .bind(id).bind(name.as_ref().map(ConversationName::as_str)).bind(creator.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        for member in members {
            sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) VALUES ($1, $2, $3)")
                .bind(id).bind(member.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)?;
        conversation_by_id(&self.pool, id).await
    }

    async fn add_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
        max_members: usize,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT kind FROM conversations WHERE id = $1 FOR UPDATE")
            .bind(conversation.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let kind: String = row.try_get("kind").map_err(db_error)?;
        let caller_is_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members WHERE conversation_id = $1 AND user_id = $2)")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !caller_is_member {
            return Err(AppError::NotFound);
        }
        if kind != "group" {
            return Err(AppError::InvalidConversationRequest);
        }
        let blocked_pair: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_blocks b JOIN conversation_members cm ON cm.conversation_id=$1 AND cm.user_id=b.blocker_id WHERE b.blocked_id=$2) OR EXISTS(SELECT 1 FROM user_blocks b JOIN conversation_members cm ON cm.conversation_id=$1 AND cm.user_id=b.blocked_id WHERE b.blocker_id=$2)")
            .bind(conversation.as_uuid()).bind(member.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if blocked_pair {
            return Err(AppError::NotFound);
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM conversation_members WHERE conversation_id = $1",
        )
        .bind(conversation.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members WHERE conversation_id = $1 AND user_id = $2)")
            .bind(conversation.as_uuid()).bind(member.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !exists && usize::try_from(count).unwrap_or(usize::MAX) >= max_members {
            return Err(AppError::ConversationMemberLimit);
        }
        sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(conversation.as_uuid()).bind(member.as_uuid()).bind(OffsetDateTime::now_utc()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn remove_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT kind FROM conversations WHERE id = $1 FOR UPDATE")
            .bind(conversation.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let kind: String = row.try_get("kind").map_err(db_error)?;
        let caller_is_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members WHERE conversation_id = $1 AND user_id = $2)")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !caller_is_member {
            return Err(AppError::NotFound);
        }
        if kind != "group" {
            return Err(AppError::InvalidConversationRequest);
        }
        let result = sqlx::query(
            "DELETE FROM conversation_members WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation.as_uuid())
        .bind(member.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_for_member(
        &self,
        caller: UserId,
        before: Option<rustchat_application::ports::ConversationCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::ConversationSummaryPage, AppError> {
        use rustchat_application::ports::{
            ConversationCursor, ConversationSummary, ConversationSummaryPage, LastMessagePreview,
            MAX_UNREAD_COUNT,
        };
        let take = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
        // `page` selects the conversations by (activity, id); `info` then adds the
        // newest visible message and the unread count once per conversation, and
        // the final select attaches members. A sender the viewer has a block
        // relationship with in either direction is invisible to both the preview
        // and the unread count, as are deleted messages.
        let rows = sqlx::query("WITH page AS (SELECT c.id, c.kind, c.name, c.created_by, c.created_at, COALESCE(c.last_message_at, c.created_at) AS activity_at FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $1 WHERE NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id) AND ($2::timestamptz IS NULL OR (COALESCE(c.last_message_at, c.created_at), c.id) < ($2, $3)) ORDER BY COALESCE(c.last_message_at, c.created_at) DESC, c.id DESC LIMIT $4), info AS (SELECT p.*, lm.sender_id AS lm_sender_id, lm.username AS lm_username, lm.sequence AS lm_sequence, lm.created_at AS lm_created_at, lm.preview AS lm_preview, lm.has_attachments AS lm_has_attachments, (SELECT count(*) FROM (SELECT 1 FROM messages m WHERE m.conversation_id = p.id AND (m.thread_root_id IS NULL OR m.also_in_channel) AND m.sequence > COALESCE((SELECT rc.sequence FROM read_cursors rc WHERE rc.conversation_id = p.id AND rc.user_id = $1), 0) AND m.sender_id <> $1 AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id = $1 AND b.blocked_id = m.sender_id) OR (b.blocker_id = m.sender_id AND b.blocked_id = $1)) LIMIT $5) unread) AS unread_count FROM page p LEFT JOIN LATERAL (SELECT m.sender_id, u.username, m.sequence, m.created_at, left(regexp_replace(m.content, '\\s+', ' ', 'g'), 120) AS preview, EXISTS (SELECT 1 FROM message_attachments a WHERE a.message_id = m.id) AS has_attachments FROM messages m JOIN users u ON u.id = m.sender_id WHERE m.conversation_id = p.id AND (m.thread_root_id IS NULL OR m.also_in_channel) AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id = $1 AND b.blocked_id = m.sender_id) OR (b.blocker_id = m.sender_id AND b.blocked_id = $1)) ORDER BY m.sequence DESC LIMIT 1) lm ON true) SELECT i.*, cm.user_id FROM info i JOIN conversation_members cm ON cm.conversation_id = i.id ORDER BY i.activity_at DESC, i.id DESC, cm.user_id")
            .bind(caller.as_uuid())
            .bind(before.map(|cursor| cursor.activity_at))
            .bind(before.map(|cursor| cursor.id.as_uuid()))
            .bind(take)
            .bind(MAX_UNREAD_COUNT)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        let mut items: Vec<ConversationSummary> = Vec::new();
        for row in rows {
            let id: Uuid = row.try_get("id").map_err(db_error)?;
            if items
                .last()
                .is_none_or(|item| item.conversation.id.as_uuid() != id)
            {
                let kind: String = row.try_get("kind").map_err(db_error)?;
                let last_message = match row
                    .try_get::<Option<Uuid>, _>("lm_sender_id")
                    .map_err(db_error)?
                {
                    Some(sender) => {
                        let text: Option<String> = row.try_get("lm_preview").map_err(db_error)?;
                        Some(LastMessagePreview {
                            sender_id: UserId::from_uuid(sender),
                            sender_username: row.try_get("lm_username").map_err(db_error)?,
                            sequence: row.try_get("lm_sequence").map_err(db_error)?,
                            created_at: row.try_get("lm_created_at").map_err(db_error)?,
                            text: text
                                .map(|text| text.trim().to_owned())
                                .filter(|text| !text.is_empty()),
                            has_attachments: row.try_get("lm_has_attachments").map_err(db_error)?,
                        })
                    }
                    None => None,
                };
                items.push(ConversationSummary {
                    conversation: Conversation {
                        id: ConversationId::from_uuid(id),
                        kind: if kind == "direct" {
                            ConversationKind::Direct
                        } else {
                            ConversationKind::Group
                        },
                        name: conversation_name(&row)?,
                        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db_error)?),
                        created_at: row.try_get("created_at").map_err(db_error)?,
                        members: Vec::new(),
                    },
                    last_activity_at: row.try_get("activity_at").map_err(db_error)?,
                    last_message,
                    unread_count: row.try_get("unread_count").map_err(db_error)?,
                });
            }
            items
                .last_mut()
                .expect("row created its conversation")
                .conversation
                .members
                .push(UserId::from_uuid(row.try_get("user_id").map_err(db_error)?));
        }
        let has_more = items.len() > limit;
        if has_more {
            items.truncate(limit);
        }
        let next_cursor = if has_more {
            items.last().map(|item| ConversationCursor {
                activity_at: item.last_activity_at,
                id: item.conversation.id,
            })
        } else {
            None
        };
        Ok(ConversationSummaryPage { items, next_cursor })
    }

    async fn find_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Conversation, AppError> {
        let row = sqlx::query("SELECT c.id, c.kind, c.name, c.created_by, c.created_at, array_agg(all_members.user_id ORDER BY all_members.user_id) AS members FROM conversations c JOIN conversation_members caller_members ON caller_members.conversation_id = c.id AND caller_members.user_id = $2 JOIN conversation_members all_members ON all_members.conversation_id = c.id WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND NOT channel_has_permission($2, ch.id, 129)) GROUP BY c.id")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let kind: String = row.try_get("kind").map_err(db_error)?;
        let members: Vec<Uuid> = row.try_get("members").map_err(db_error)?;
        Ok(Conversation {
            id: ConversationId::from_uuid(row.try_get("id").map_err(db_error)?),
            kind: if kind == "direct" {
                ConversationKind::Direct
            } else {
                ConversationKind::Group
            },
            name: conversation_name(&row)?,
            created_by: UserId::from_uuid(row.try_get("created_by").map_err(db_error)?),
            created_at: row.try_get("created_at").map_err(db_error)?,
            members: members.into_iter().map(UserId::from_uuid).collect(),
        })
    }

    async fn members_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<User>, AppError> {
        let rows = sqlx::query("SELECT u.id, u.username, u.created_at FROM users u JOIN conversation_members target_members ON target_members.user_id = u.id JOIN conversation_members caller_members ON caller_members.conversation_id = target_members.conversation_id AND caller_members.user_id = $2 WHERE target_members.conversation_id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = $1 AND NOT channel_has_permission($2, ch.id, 129)) ORDER BY u.username")
            .bind(conversation.as_uuid())
            .bind(caller.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        if rows.is_empty() {
            return Err(AppError::NotFound);
        }
        rows.iter()
            .map(|row| user_from(row, "id", "username", "created_at"))
            .collect()
    }

    async fn members_presence_for_member(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<Vec<(User, bool)>, AppError> {
        let rows = sqlx::query("SELECT u.id, u.username, u.created_at, p.presence_visible FROM users u JOIN user_profiles p ON p.user_id = u.id JOIN conversation_members target_members ON target_members.user_id = u.id JOIN conversation_members caller_members ON caller_members.conversation_id = target_members.conversation_id AND caller_members.user_id = $2 WHERE target_members.conversation_id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = $1 AND NOT channel_has_permission($2, ch.id, 129)) ORDER BY u.username")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        if rows.is_empty() {
            return Err(AppError::NotFound);
        }
        rows.iter()
            .map(|row| {
                Ok((
                    user_from(row, "id", "username", "created_at")?,
                    row.try_get("presence_visible").map_err(db_error)?,
                ))
            })
            .collect()
    }

    async fn share_conversation(&self, first: UserId, second: UserId) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM conversation_members a JOIN conversation_members b ON b.conversation_id = a.conversation_id WHERE a.user_id = $1 AND b.user_id = $2) AND NOT EXISTS (SELECT 1 FROM user_blocks WHERE (blocker_id=$1 AND blocked_id=$2) OR (blocker_id=$2 AND blocked_id=$1))")
            .bind(first.as_uuid()).bind(second.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)
    }
}
