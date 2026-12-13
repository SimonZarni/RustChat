//! Messages, reactions, threads, drafts and the spam/slow-mode guards.

mod annotations;
mod cursors;
mod drafts;
mod forum;
mod history;
mod threads;
mod writing;

use std::collections::HashSet;

use rustchat_application::error::AppError;
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId, Username},
    message::{Message, MessageContent},
};
use sqlx::{PgPool, Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use super::db_error;

pub(super) fn message_from_row(row: &PgRow) -> Result<Message, AppError> {
    let raw_content: String = row.try_get("content").map_err(db_error)?;
    let mentioned_user_ids: Vec<Uuid> = row.try_get("mentioned_user_ids").map_err(db_error)?;
    Ok(Message {
        id: MessageId::from_uuid(row.try_get("id").map_err(db_error)?),
        conversation_id: ConversationId::from_uuid(
            row.try_get("conversation_id").map_err(db_error)?,
        ),
        sender_id: row
            .try_get::<Option<Uuid>, _>("sender_id")
            .map_err(db_error)?
            .map(UserId::from_uuid),
        webhook_name: row.try_get("webhook_name").map_err(db_error)?,
        sequence: row.try_get("sequence").map_err(db_error)?,
        client_message_id: row.try_get("client_message_id").map_err(db_error)?,
        reply_to_message_id: row
            .try_get::<Option<Uuid>, _>("reply_to_message_id")
            .map_err(db_error)?
            .map(MessageId::from_uuid),
        thread_root_id: row
            .try_get::<Option<Uuid>, _>("thread_root_id")
            .map_err(db_error)?
            .map(MessageId::from_uuid),
        also_in_channel: row.try_get("also_in_channel").map_err(db_error)?,
        thread_reply_count: row.try_get("thread_reply_count").map_err(db_error)?,
        thread_last_reply_at: row.try_get("thread_last_reply_at").map_err(db_error)?,
        mentioned_user_ids: mentioned_user_ids
            .into_iter()
            .map(UserId::from_uuid)
            .collect(),
        content: MessageContent::parse_stored(raw_content).map_err(AppError::internal)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
        edited_at: row.try_get("edited_at").map_err(db_error)?,
        deleted_at: row.try_get("deleted_at").map_err(db_error)?,
    })
}

fn mention_usernames(content: &str) -> Vec<String> {
    let bytes = content.as_bytes();
    let mut found = HashSet::new();
    for (at, byte) in bytes.iter().enumerate() {
        if *byte != b'@' || (at > 0 && is_username_byte(bytes[at - 1])) {
            continue;
        }
        let mut end = at + 1;
        while end < bytes.len() && is_username_byte(bytes[end]) {
            end += 1;
        }
        if !(3..=32).contains(&(end - at - 1)) {
            continue;
        }
        if let Ok(username) = Username::parse(&content[at + 1..end]) {
            found.insert(username.to_string());
        }
        if found.len() >= 100 {
            break;
        }
    }
    let mut names: Vec<_> = found.into_iter().collect();
    names.sort_unstable();
    names
}

fn is_username_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

pub(super) async fn resolve_mentions(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: ConversationId,
    content: &str,
) -> Result<Vec<UserId>, AppError> {
    let usernames = mention_usernames(content);
    if usernames.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT u.id FROM users u JOIN conversation_members cm ON cm.user_id = u.id \
         WHERE cm.conversation_id = $1 AND u.username = ANY($2) ORDER BY u.id",
    )
    .bind(conversation.as_uuid())
    .bind(usernames)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(rows.into_iter().map(UserId::from_uuid).collect())
}

pub(super) async fn insert_mentions(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    message: MessageId,
    conversation: ConversationId,
    mentioned_user_ids: &[UserId],
) -> Result<(), AppError> {
    for user in mentioned_user_ids {
        sqlx::query("INSERT INTO message_mentions (message_id, conversation_id, user_id) VALUES ($1, $2, $3)")
            .bind(message.as_uuid())
            .bind(conversation.as_uuid())
            .bind(user.as_uuid())
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
    }
    Ok(())
}

async fn append_message_update_event(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    row: &PgRow,
    event_type: &str,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    let id: Uuid = row.try_get("id").map_err(db_error)?;
    let conversation: Uuid = row.try_get("conversation_id").map_err(db_error)?;
    let sequence: i64 = row.try_get("sequence").map_err(db_error)?;
    let event_id = MessageId::new().as_uuid();
    let payload = serde_json::json!({"message_id": id, "event_type": event_type});
    sqlx::query("INSERT INTO outbox_events (id, conversation_id, sequence, event_type, payload, created_at) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(event_id).bind(conversation).bind(sequence).bind(event_type).bind(payload).bind(now)
        .execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

#[derive(Clone)]
pub struct PgMessageRepository {
    pool: PgPool,
    private_duplicate_limit: u32,
}

impl PgMessageRepository {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            private_duplicate_limit: 0,
        }
    }

    pub fn with_private_duplicate_limit(mut self, limit: u32) -> Self {
        self.private_duplicate_limit = limit;
        self
    }

    /// Remove a bounded batch of expired edit hashes. Multiple instances can run this safely.
    pub async fn cleanup_expired_spam_edits(&self) -> Result<u64, AppError> {
        sqlx::query("DELETE FROM private_spam_hashes WHERE ctid IN (SELECT ctid FROM private_spam_hashes WHERE observed_at<=clock_timestamp()-interval '1 minute' ORDER BY observed_at LIMIT 1000 FOR UPDATE SKIP LOCKED)")
            .execute(&self.pool).await.map_err(db_error)?;
        let result = sqlx::query("WITH expired AS (SELECT ctid FROM community_spam_edit_history WHERE observed_at<=clock_timestamp()-interval '1 minute' ORDER BY observed_at LIMIT 1000 FOR UPDATE SKIP LOCKED) DELETE FROM community_spam_edit_history h USING expired WHERE h.ctid=expired.ctid")
            .execute(&self.pool).await.map_err(db_error)?;
        Ok(result.rows_affected())
    }
}

async fn enforce_community_timeout(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: ConversationId,
    caller: UserId,
) -> Result<(), AppError> {
    let community: Option<Uuid> =
        sqlx::query_scalar("SELECT community_id FROM community_channels WHERE conversation_id=$1")
            .bind(conversation.as_uuid())
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?;
    if let Some(community) = community {
        let member: Option<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM community_members WHERE community_id=$1 AND user_id=$2 FOR UPDATE",
        )
        .bind(community)
        .bind(caller.as_uuid())
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?;
        if member.is_none() {
            return Err(AppError::NotFound);
        }
        let timed_out: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM community_timeouts WHERE community_id=$1 AND user_id=$2 AND expires_at>clock_timestamp())").bind(community).bind(caller.as_uuid()).fetch_one(&mut **tx).await.map_err(db_error)?;
        if timed_out {
            return Err(AppError::MemberTimedOut);
        }
    }
    Ok(())
}

async fn check_private_duplicate(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: ConversationId,
    caller: UserId,
    hash: &[u8],
    limit: u32,
    exclude: Option<MessageId>,
) -> Result<bool, AppError> {
    if limit == 0 || hash.is_empty() {
        return Ok(false);
    }
    let private: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations c WHERE c.id=$1 AND c.kind IN ('direct','group') AND NOT EXISTS(SELECT 1 FROM community_channels ch WHERE ch.conversation_id=c.id))").bind(conversation.as_uuid()).fetch_one(&mut **tx).await.map_err(db_error)?;
    if !private {
        return Ok(false);
    }
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(caller.as_uuid())
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
    let count: i64 = sqlx::query_scalar("SELECT count(DISTINCT message_id) FROM private_spam_hashes WHERE actor_id=$1 AND content_hash=$2 AND observed_at>clock_timestamp()-interval '1 minute' AND ($3::uuid IS NULL OR message_id<>$3)")
        .bind(caller.as_uuid()).bind(hash).bind(exclude.map(|id|id.as_uuid())).fetch_one(&mut **tx).await.map_err(db_error)?;
    if count >= i64::from(limit) {
        return Err(AppError::SpamBlocked {
            reason: "repeated message limit reached; try again later",
        });
    }
    Ok(true)
}

async fn remember_private_hash(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    caller: UserId,
    message: MessageId,
    hash: &[u8],
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO private_spam_hashes(actor_id,message_id,content_hash) VALUES($1,$2,$3) ON CONFLICT(actor_id,message_id,content_hash) DO UPDATE SET observed_at=clock_timestamp()")
        .bind(caller.as_uuid()).bind(message.as_uuid()).bind(hash).execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

// The community-member row serializes checks across channels and server instances.
async fn check_community_spam(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: ConversationId,
    caller: UserId,
    mentions: usize,
    hash: &[u8],
    check_rate: bool,
    exclude_message: Option<MessageId>,
) -> Result<Option<(Uuid, &'static str)>, AppError> {
    let row = sqlx::query("SELECT c.id,c.spam_message_limit,c.spam_new_member_limit,c.spam_mention_limit,c.spam_duplicate_limit,cm.joined_at > now()-c.spam_new_member_hours * interval '1 hour' AS is_new FROM community_channels ch JOIN communities c ON c.id=ch.community_id JOIN community_members cm ON cm.community_id=c.id AND cm.user_id=$2 WHERE ch.conversation_id=$1 FOR UPDATE OF cm")
        .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut **tx).await.map_err(db_error)?;
    let Some(row) = row else { return Ok(None) };
    let community: Uuid = row.try_get("id").map_err(db_error)?;
    let mention_limit: i32 = row.try_get("spam_mention_limit").map_err(db_error)?;
    if mention_limit > 0 && mentions > mention_limit as usize {
        return Ok(Some((community, "too many mentions in one message")));
    }
    let normal: i32 = row.try_get("spam_message_limit").map_err(db_error)?;
    let new_limit: i32 = row.try_get("spam_new_member_limit").map_err(db_error)?;
    let is_new: bool = row.try_get("is_new").map_err(db_error)?;
    let limit = if is_new && new_limit > 0 {
        new_limit
    } else {
        normal
    };
    let duplicate: i32 = row.try_get("spam_duplicate_limit").map_err(db_error)?;
    if check_rate && limit > 0 {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM messages m JOIN community_channels ch ON ch.conversation_id=m.conversation_id WHERE ch.community_id=$1 AND m.sender_id=$2 AND m.created_at>clock_timestamp()-interval '1 minute'")
            .bind(community).bind(caller.as_uuid()).fetch_one(&mut **tx).await.map_err(db_error)?;
        if count >= i64::from(limit) {
            return Ok(Some((
                community,
                "message rate limit reached; try again later",
            )));
        }
    }
    if duplicate > 0 && !hash.is_empty() {
        let count: i64 = sqlx::query_scalar("SELECT count(DISTINCT message_id) FROM (SELECT m.id AS message_id FROM messages m JOIN community_channels ch ON ch.conversation_id=m.conversation_id WHERE ch.community_id=$1 AND m.sender_id=$2 AND m.spam_content_hash=$3 AND m.created_at>clock_timestamp()-interval '1 minute' AND ($4::uuid IS NULL OR m.id<>$4) UNION ALL SELECT e.message_id FROM community_spam_edit_history e WHERE e.community_id=$1 AND e.actor_id=$2 AND e.content_hash=$3 AND e.observed_at>clock_timestamp()-interval '1 minute' AND ($4::uuid IS NULL OR e.message_id<>$4)) recent")
            .bind(community).bind(caller.as_uuid()).bind(hash).bind(exclude_message.map(|id| id.as_uuid())).fetch_one(&mut **tx).await.map_err(db_error)?;
        if count >= i64::from(duplicate) {
            return Ok(Some((
                community,
                "repeated message limit reached; try again later",
            )));
        }
    }
    Ok(None)
}
async fn record_spam_block(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    community: Uuid,
    caller: UserId,
    conversation: ConversationId,
    reason: &str,
) -> Result<(), AppError> {
    // A member's community row is already locked by the caller, so concurrent
    // attempts for the same member cannot lose increments across instances.
    let updated = sqlx::query("UPDATE community_audit_log SET details=jsonb_set(jsonb_set(details,'{count}',to_jsonb(COALESCE((details->>'count')::bigint,1)+1)),'{last_blocked_at}',to_jsonb(clock_timestamp())) WHERE id=(SELECT id FROM community_audit_log WHERE community_id=$1 AND actor_id=$2 AND event_type='spam.message_blocked' AND details->>'reason'=$3 AND details->>'conversation_id'=$4::uuid::text AND created_at>clock_timestamp()-interval '1 minute' ORDER BY created_at DESC,id DESC LIMIT 1)")
        .bind(community).bind(caller.as_uuid()).bind(reason).bind(conversation.as_uuid()).execute(&mut **tx).await.map_err(db_error)?;
    if updated.rows_affected() == 0 {
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'spam.message_blocked',jsonb_build_object('conversation_id',$4::uuid,'reason',$5::text,'count',1,'last_blocked_at',clock_timestamp()),clock_timestamp())")
            .bind(Uuid::now_v7()).bind(community).bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(reason).execute(&mut **tx).await.map_err(db_error)?;
    }
    Ok(())
}

async fn enforce_channel_slow_mode(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation: ConversationId,
    caller: UserId,
) -> Result<(), AppError> {
    let row = sqlx::query(
        "SELECT id,slow_mode_seconds FROM community_channels WHERE conversation_id=$1 FOR UPDATE",
    )
    .bind(conversation.as_uuid())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    let Some(row) = row else {
        return Ok(());
    };
    let channel: Uuid = row.try_get("id").map_err(db_error)?;
    let seconds: i32 = row.try_get("slow_mode_seconds").map_err(db_error)?;
    let remaining: Option<i64> = sqlx::query_scalar("SELECT ceil(extract(epoch FROM (last_sent_at + $3::integer * interval '1 second' - clock_timestamp())))::bigint FROM channel_slow_mode_sends WHERE channel_id=$1 AND user_id=$2")
        .bind(channel).bind(caller.as_uuid()).bind(seconds).fetch_optional(&mut **tx).await.map_err(db_error)?;
    if seconds > 0 && remaining.is_some_and(|value| value > 0) {
        return Err(AppError::SlowMode {
            retry_after_secs: u64::try_from(remaining.unwrap_or(1)).unwrap_or(1),
        });
    }
    sqlx::query("INSERT INTO channel_slow_mode_sends(channel_id,user_id,last_sent_at) VALUES($1,$2,clock_timestamp()) ON CONFLICT(channel_id,user_id) DO UPDATE SET last_sent_at=EXCLUDED.last_sent_at")
        .bind(channel).bind(caller.as_uuid()).execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

pub(super) async fn authorize_draft(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    caller: UserId,
    conversation: ConversationId,
    root: Option<MessageId>,
) -> Result<(), AppError> {
    let allowed = sqlx::query("SELECT cm.user_id FROM conversation_members cm WHERE cm.conversation_id=$1 AND cm.user_id=$2 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id=cm.conversation_id AND NOT channel_has_permission($2,ch.id,129)) AND ($3::uuid IS NULL OR EXISTS (SELECT 1 FROM messages m WHERE m.id=$3 AND m.conversation_id=$1 AND m.thread_root_id IS NULL)) FOR UPDATE OF cm")
        .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(root.map(|id| id.as_uuid())).fetch_optional(&mut **tx).await.map_err(db_error)?;
    if allowed.is_none() {
        return Err(AppError::NotFound);
    }
    Ok(())
}
