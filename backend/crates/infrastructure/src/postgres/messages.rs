//! Messages, reactions, threads, drafts and the spam/slow-mode guards.

use std::collections::HashSet;

use async_trait::async_trait;
use rustchat_application::{error::AppError, ports::MessageRepository};
use rustchat_domain::{
    conversation::ConversationKind,
    identity::{AttachmentId, ConversationId, MessageId, UserId, Username},
    message::{
        DeliveryCursor, Message, MessageContent, MessagePage, MessageReaction, ReactionEmoji,
        ReactionMutation, ReadCursor,
    },
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use super::attachments::attachment_from_row;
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

#[async_trait]
impl MessageRepository for PgMessageRepository {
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
    async fn thread_inbox(
        &self,
        caller: UserId,
        before: Option<rustchat_application::ports::ThreadInboxCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::ThreadInboxPage, AppError> {
        use rustchat_application::ports::{ThreadInboxCursor, ThreadInboxItem, ThreadInboxPage};
        let rows = sqlx::query("WITH inbox AS (SELECT root.id, root.conversation_id, ch.community_id, COALESCE(ch.name, c.name, (SELECT string_agg(u.username, ', ' ORDER BY u.username) FROM conversation_members peers JOIN users u ON u.id=peers.user_id WHERE peers.conversation_id=c.id AND peers.user_id<>$1), 'Conversation') AS conversation_name, CASE WHEN root.deleted_at IS NOT NULL THEN 'Message deleted' WHEN EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=root.sender_id) OR (b.blocker_id=root.sender_id AND b.blocked_id=$1)) THEN 'Message unavailable' WHEN root.content='' THEN 'Attachment' ELSE left(regexp_replace(root.content, '\\s+', ' ', 'g'), 120) END AS preview, COALESCE(root.thread_last_reply_at,root.created_at) AS activity, (SELECT count(*) FROM messages r WHERE r.conversation_id=root.conversation_id AND r.thread_root_id=root.id AND r.sequence>tr.last_read_sequence AND r.deleted_at IS NULL AND r.sender_id IS DISTINCT FROM $1 AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=r.sender_id) OR (b.blocker_id=r.sender_id AND b.blocked_id=$1))) AS unread_count FROM thread_reads tr JOIN messages root ON root.id=tr.thread_root_id AND root.thread_root_id IS NULL JOIN conversations c ON c.id=root.conversation_id JOIN conversation_members cm ON cm.conversation_id=c.id AND cm.user_id=$1 LEFT JOIN community_channels ch ON ch.conversation_id=c.id WHERE tr.user_id=$1 AND tr.following AND (ch.id IS NULL OR (ch.channel_type='text' AND channel_has_permission($1,ch.id,129)))) SELECT * FROM inbox WHERE ($2::boolean IS NULL OR (unread_count>0,activity,id)<($2,$3,$4)) ORDER BY (unread_count>0) DESC,activity DESC,id DESC LIMIT $5")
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
        let root_row = sqlx::query("SELECT m.id,m.conversation_id,m.sender_id,m.webhook_name,m.sequence,m.client_message_id,m.reply_to_message_id,m.thread_root_id,m.also_in_channel,m.thread_reply_count,m.thread_last_reply_at,m.content,m.created_at,m.edited_at,m.deleted_at,ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id=m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$3 WHERE m.id=$1 AND m.conversation_id=$2 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type='text' AND channel_has_permission($3,ch.id,129)))")
            .bind(root.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let rows = sqlx::query("SELECT m.id,m.conversation_id,m.sender_id,m.webhook_name,m.sequence,m.client_message_id,m.reply_to_message_id,m.thread_root_id,m.also_in_channel,m.thread_reply_count,m.thread_last_reply_at,m.content,m.created_at,m.edited_at,m.deleted_at,ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id=m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$3 WHERE m.thread_root_id=$1 AND m.conversation_id=$2 AND (ch.id IS NULL OR (ch.channel_type='text' AND channel_has_permission($3,ch.id,129))) AND ($4::bigint IS NULL OR m.sequence<$4) ORDER BY m.sequence DESC LIMIT $5")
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
        let changed = sqlx::query("INSERT INTO thread_reads(user_id,thread_root_id,following) SELECT $1,m.id,$4 FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$1 WHERE m.id=$2 AND m.conversation_id=$3 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type='text' AND channel_has_permission($1,ch.id,129))) ON CONFLICT(user_id,thread_root_id) DO UPDATE SET following=EXCLUDED.following, updated_at=now()")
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
        let result: Option<i64> = sqlx::query_scalar("INSERT INTO thread_reads(user_id,thread_root_id,last_read_sequence,updated_at) SELECT $1,m.id,$4,now() FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$1 WHERE m.id=$2 AND m.conversation_id=$3 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type='text' AND channel_has_permission($1,ch.id,129))) AND (m.sender_id=$1 OR EXISTS(SELECT 1 FROM thread_reads t WHERE t.user_id=$1 AND t.thread_root_id=m.id)) AND $4>=0 AND $4<=COALESCE((SELECT max(sequence) FROM messages WHERE thread_root_id=m.id),0) ON CONFLICT(user_id,thread_root_id) DO UPDATE SET last_read_sequence=GREATEST(thread_reads.last_read_sequence,EXCLUDED.last_read_sequence),updated_at=now() RETURNING last_read_sequence")
            .bind(caller.as_uuid()).bind(root.as_uuid()).bind(conversation.as_uuid()).bind(sequence).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let result = result.ok_or(AppError::NotFound)?;
        sqlx::query("UPDATE notifications n SET read_at=COALESCE(n.read_at,now()) FROM messages m WHERE n.recipient_id=$1 AND n.kind='thread_reply' AND n.message_id=m.id AND m.thread_root_id=$2 AND m.sequence<=$3 AND n.read_at IS NULL")
            .bind(caller.as_uuid()).bind(root.as_uuid()).bind(result).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(result)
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

    async fn send(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
    ) -> Result<Message, AppError> {
        self.send_with_attachments(
            caller,
            conversation,
            client_message_id,
            reply_to_message_id,
            content,
            Vec::new(),
        )
        .await
    }

    async fn send_with_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        client_message_id: MessageId,
        reply_to_message_id: Option<MessageId>,
        content: MessageContent,
        attachments: Vec<AttachmentId>,
    ) -> Result<Message, AppError> {
        self.send_thread_message(rustchat_application::ports::ThreadMessageRequest {
            caller,
            conversation,
            client_message_id,
            reply_to_message_id,
            thread_root_id: None,
            also_in_channel: false,
            content,
            attachments,
            draft_clear: None,
        })
        .await
    }

    async fn send_thread_message(
        &self,
        request: rustchat_application::ports::ThreadMessageRequest,
    ) -> Result<Message, AppError> {
        let rustchat_application::ports::ThreadMessageRequest {
            caller,
            conversation,
            client_message_id,
            reply_to_message_id,
            thread_root_id,
            also_in_channel,
            content,
            attachments,
            draft_clear,
        } = request;
        if attachments.len() > 10 {
            return Err(AppError::InvalidAttachmentRequest);
        }
        let mut unique = HashSet::new();
        if attachments.iter().any(|id| !unique.insert(id.as_uuid())) {
            return Err(AppError::InvalidAttachmentRequest);
        }
        let fingerprint: [u8; 32] = if let Some(root) = thread_root_id {
            let mut hash = Sha256::new();
            hash.update(b"rustchat-thread-v1\0");
            hash.update(root.as_uuid().as_bytes());
            if also_in_channel {
                hash.update(b"also-in-channel");
            }
            hash.update(
                reply_to_message_id
                    .map(|id| id.as_uuid())
                    .unwrap_or(Uuid::nil())
                    .as_bytes(),
            );
            hash.update(content.as_str().as_bytes());
            for attachment in &attachments {
                hash.update(attachment.as_uuid().as_bytes());
            }
            hash.finalize().into()
        } else if let Some(reply_id) = reply_to_message_id {
            let mut fingerprint_hash = Sha256::new();
            fingerprint_hash.update(content.as_str().as_bytes());
            fingerprint_hash.update([0]);
            fingerprint_hash.update(reply_id.as_uuid().as_bytes());
            for attachment in &attachments {
                fingerprint_hash.update(attachment.as_uuid().as_bytes());
            }
            fingerprint_hash.finalize().into()
        } else {
            if attachments.is_empty() {
                Sha256::digest(content.as_str().as_bytes()).into()
            } else {
                let mut fingerprint_hash = Sha256::new();
                fingerprint_hash.update(content.as_str().as_bytes());
                for attachment in &attachments {
                    fingerprint_hash.update(attachment.as_uuid().as_bytes());
                }
                fingerprint_hash.finalize().into()
            }
        };
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed = sqlx::query("SELECT c.id FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $2 WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65))) AND NOT EXISTS (SELECT 1 FROM conversations d JOIN conversation_members other ON other.conversation_id=d.id AND other.user_id<>$2 JOIN user_blocks b ON ((b.blocker_id=$2 AND b.blocked_id=other.user_id) OR (b.blocker_id=other.user_id AND b.blocked_id=$2)) WHERE d.id=$1 AND d.kind='direct') FOR UPDATE OF c")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if allowed.is_none() {
            return Err(AppError::NotFound);
        }

        if also_in_channel {
            let channel: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM community_channels WHERE conversation_id=$1 AND channel_type='text')").bind(conversation.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !channel || thread_root_id.is_none() {
                return Err(AppError::NotFound);
            }
        }
        if let Some(root) = thread_root_id {
            let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id WHERE m.id=$1 AND m.conversation_id=$2 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type='text' AND channel_has_permission($3,ch.id,129))))")
                .bind(root.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !valid {
                return Err(AppError::NotFound);
            }
        }

        let existing = sqlx::query("SELECT id, conversation_id, sender_id, webhook_name, sequence, client_message_id, reply_to_message_id, thread_root_id, also_in_channel, thread_reply_count, thread_last_reply_at, content, request_fingerprint, created_at, edited_at, deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = messages.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages WHERE conversation_id = $1 AND sender_id = $2 AND client_message_id = $3")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(client_message_id.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if let Some(row) = existing {
            let stored_fingerprint: Vec<u8> =
                row.try_get("request_fingerprint").map_err(db_error)?;
            if stored_fingerprint.as_slice() != fingerprint {
                return Err(AppError::IdempotencyConflict);
            }
            let message = message_from_row(&row)?;
            tx.commit().await.map_err(db_error)?;
            return Ok(message);
        }

        // Serialize a new channel message with timeout changes; accepted retries above remain idempotent.
        enforce_community_timeout(&mut tx, conversation, caller).await?;
        if let Some(reply_id) = reply_to_message_id {
            let target_exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM messages WHERE id = $1 AND conversation_id = $2)",
            )
            .bind(reply_id.as_uuid())
            .bind(conversation.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            if !target_exists {
                return Err(AppError::NotFound);
            }
        }

        if !attachments.is_empty() {
            let available: i64 = sqlx::query_scalar("SELECT count(*) FROM message_attachments WHERE id = ANY($1) AND conversation_id = $2 AND owner_id = $3 AND state = 'ready' AND message_id IS NULL")
                .bind(attachments.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>()).bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if available != attachments.len() as i64 {
                return Err(AppError::NotFound);
            }
        }

        let mentioned_user_ids = resolve_mentions(&mut tx, conversation, content.as_str()).await?;
        let normalized = content.as_str().trim().to_lowercase();
        let spam_hash = if normalized.is_empty() {
            Vec::new()
        } else {
            Sha256::digest(normalized.as_bytes()).to_vec()
        };
        if let Some((community, reason)) = check_community_spam(
            &mut tx,
            conversation,
            caller,
            mentioned_user_ids.len(),
            &spam_hash,
            true,
            None,
        )
        .await?
        {
            record_spam_block(&mut tx, community, caller, conversation, reason).await?;
            tx.commit().await.map_err(db_error)?;
            return Err(AppError::SpamBlocked { reason });
        }
        let remember_private = check_private_duplicate(
            &mut tx,
            conversation,
            caller,
            &spam_hash,
            self.private_duplicate_limit,
            None,
        )
        .await?;
        enforce_channel_slow_mode(&mut tx, conversation, caller).await?;

        let raw_now = OffsetDateTime::now_utc();
        let now = raw_now
            .replace_nanosecond(raw_now.nanosecond() / 1000 * 1000)
            .unwrap_or(raw_now);
        // last_message_at only moves forward and drives the list's activity order.
        let sequence: i64 = sqlx::query_scalar("UPDATE conversations SET last_sequence = last_sequence + 1, last_message_at = CASE WHEN $3 THEN last_message_at ELSE GREATEST(last_message_at, $2) END WHERE id = $1 RETURNING last_sequence")
            .bind(conversation.as_uuid()).bind(now).bind(thread_root_id.is_some() && !also_in_channel).fetch_one(&mut *tx).await.map_err(db_error)?;
        let id = MessageId::new();
        sqlx::query("INSERT INTO messages (id, conversation_id, sequence, sender_id, client_message_id, reply_to_message_id, content, request_fingerprint, created_at, thread_root_id, also_in_channel, spam_content_hash) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, CASE WHEN EXISTS(SELECT 1 FROM community_channels WHERE conversation_id=$2) THEN $12 ELSE NULL END)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(sequence).bind(caller.as_uuid()).bind(client_message_id.as_uuid()).bind(reply_to_message_id.map(|reply| reply.as_uuid())).bind(content.as_str()).bind(fingerprint.as_slice()).bind(now).bind(thread_root_id.map(|root| root.as_uuid())).bind(also_in_channel).bind(if spam_hash.is_empty() { None } else { Some(&spam_hash) })
            .execute(&mut *tx).await.map_err(db_error)?;
        if let Some(draft) = draft_clear {
            sqlx::query("UPDATE message_drafts SET content='', reply_to_message_id=NULL, revision=revision+1, operation_id=$5, updated_at=now() WHERE conversation_id=$1 AND user_id=$2 AND thread_root_id IS NOT DISTINCT FROM $3 AND revision=$4 AND content=$6")
                .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(thread_root_id.map(|root| root.as_uuid())).bind(draft.revision).bind(client_message_id.as_uuid()).bind(draft.content).execute(&mut *tx).await.map_err(db_error)?;
        }
        if remember_private {
            remember_private_hash(&mut tx, caller, id, &spam_hash).await?;
        }
        if let Some(root) = thread_root_id {
            sqlx::query("UPDATE messages SET thread_reply_count=thread_reply_count+1, thread_last_reply_at=$2 WHERE id=$1").bind(root.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        }
        if !attachments.is_empty() {
            let changed = sqlx::query("UPDATE message_attachments a SET message_id = $1, position = linked.ordinality::smallint FROM unnest($2::uuid[]) WITH ORDINALITY AS linked(id, ordinality) WHERE a.id = linked.id AND a.conversation_id = $3 AND a.owner_id = $4 AND a.state = 'ready' AND a.message_id IS NULL AND a.expires_at > now()")
                .bind(id.as_uuid()).bind(attachments.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>()).bind(conversation.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
            if changed.rows_affected() != attachments.len() as u64 {
                return Err(AppError::NotFound);
            }
        }
        insert_mentions(&mut tx, id, conversation, &mentioned_user_ids).await?;
        if let Some(root) = thread_root_id {
            // Following is independent of the channel read cursor. Root authors,
            // reply authors and explicitly mentioned members follow automatically.
            sqlx::query("INSERT INTO thread_reads(user_id,thread_root_id,last_read_sequence,updated_at) SELECT DISTINCT users.user_id,$1,0,$4 FROM (SELECT sender_id AS user_id FROM messages WHERE id=$1 UNION SELECT $2 UNION SELECT unnest($3::uuid[]) UNION SELECT dm.user_id FROM conversation_members dm JOIN conversations dc ON dc.id=dm.conversation_id WHERE dc.id=$5 AND dc.kind='direct' AND NOT EXISTS(SELECT 1 FROM community_channels dch WHERE dch.conversation_id=dc.id)) users JOIN conversation_members cm ON cm.user_id=users.user_id AND cm.conversation_id=$5 LEFT JOIN community_channels ch ON ch.conversation_id=cm.conversation_id WHERE users.user_id IS NOT NULL AND (ch.id IS NULL OR channel_has_permission(users.user_id,ch.id,129)) ON CONFLICT DO NOTHING")
                .bind(root.as_uuid()).bind(caller.as_uuid()).bind(mentioned_user_ids.iter().map(UserId::as_uuid).collect::<Vec<_>>()).bind(now).bind(conversation.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,conversation_id,message_id,created_at) SELECT gen_random_uuid(),r.user_id,$2,'thread_reply',$3,$4,$3,$5 FROM thread_reads r JOIN conversation_members cm ON cm.user_id=r.user_id AND cm.conversation_id=$4 LEFT JOIN community_channels ch ON ch.conversation_id=cm.conversation_id WHERE r.thread_root_id=$1 AND r.following AND r.user_id<>$2 AND (ch.id IS NULL OR channel_has_permission(r.user_id,ch.id,129)) AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=r.user_id AND b.blocked_id=$2) OR (b.blocker_id=$2 AND b.blocked_id=r.user_id)) AND NOT EXISTS(SELECT 1 FROM conversation_notification_preferences p WHERE p.user_id=r.user_id AND p.conversation_id=$4 AND (p.muted OR (p.muted_until IS NOT NULL AND p.muted_until>now()) OR (CASE WHEN r.user_id=ANY($6::uuid[]) THEN NOT p.mentions_enabled ELSE NOT p.messages_enabled END))) ON CONFLICT DO NOTHING")
                .bind(root.as_uuid()).bind(caller.as_uuid()).bind(id.as_uuid()).bind(conversation.as_uuid()).bind(now).bind(mentioned_user_ids.iter().map(UserId::as_uuid).collect::<Vec<_>>()).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("UPDATE thread_reads SET last_read_sequence=GREATEST(last_read_sequence,$3),updated_at=$4 WHERE thread_root_id=$1 AND user_id=$2")
                .bind(root.as_uuid()).bind(caller.as_uuid()).bind(sequence).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        }
        let payload = serde_json::json!({
            "type": "message.created",
            "version": 1,
            "event_id": id.as_uuid(),
            "conversation_id": conversation.as_uuid(),
            "sequence": sequence,
            "occurred_at": now.format(&time::format_description::well_known::Rfc3339).map_err(AppError::internal)?,
            "payload": { "message_id": id.as_uuid(), "sender_id": caller.as_uuid(), "client_message_id": client_message_id.as_uuid(), "reply_to_message_id": reply_to_message_id.map(|reply| reply.as_uuid()), "thread_root_id": thread_root_id.map(|root| root.as_uuid()), "also_in_channel": also_in_channel, "mentioned_user_ids": mentioned_user_ids.iter().map(|user| user.as_uuid()).collect::<Vec<_>>(), "content": content.as_str() }
        });
        sqlx::query("INSERT INTO outbox_events (id, conversation_id, sequence, event_type, payload, created_at) VALUES ($1, $2, $3, 'message.created', $4, $5)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(sequence).bind(payload).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        let direct_peer: Option<Uuid> = sqlx::query_scalar("SELECT cm.user_id FROM conversations c JOIN conversation_members cm ON cm.conversation_id=c.id WHERE c.id=$1 AND c.kind='direct' AND cm.user_id<>$2")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if let Some(recipient) = direct_peer.filter(|_| thread_root_id.is_none()) {
            sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,conversation_id,message_id,created_at) SELECT $1,$2,$3,'direct_message',$4,$5,$4,$6 WHERE NOT EXISTS(SELECT 1 FROM conversation_notification_preferences p WHERE p.user_id=$2 AND p.conversation_id=$5 AND (p.muted OR (p.muted_until IS NOT NULL AND p.muted_until>now()) OR NOT p.messages_enabled)) ON CONFLICT DO NOTHING")
                .bind(Uuid::now_v7()).bind(recipient).bind(caller.as_uuid()).bind(id.as_uuid()).bind(conversation.as_uuid()).bind(now)
                .execute(&mut *tx).await.map_err(db_error)?;
        }
        for recipient in &mentioned_user_ids {
            if thread_root_id.is_some() {
                break;
            }
            if *recipient == caller {
                continue;
            }
            sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,conversation_id,message_id,created_at) SELECT $1,$2,$3,'mention',$4,$5,$4,$6 WHERE NOT EXISTS(SELECT 1 FROM user_blocks WHERE (blocker_id=$2 AND blocked_id=$3) OR (blocker_id=$3 AND blocked_id=$2)) AND NOT EXISTS(SELECT 1 FROM conversation_notification_preferences p WHERE p.user_id=$2 AND p.conversation_id=$5 AND (p.muted OR (p.muted_until IS NOT NULL AND p.muted_until>now()) OR NOT p.mentions_enabled)) ON CONFLICT DO NOTHING")
                .bind(Uuid::now_v7()).bind(recipient.as_uuid()).bind(caller.as_uuid()).bind(id.as_uuid()).bind(conversation.as_uuid()).bind(now)
                .execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)?;
        Ok(Message {
            id,
            conversation_id: conversation,
            sender_id: Some(caller),
            webhook_name: None,
            sequence,
            client_message_id: client_message_id.as_uuid(),
            reply_to_message_id,
            thread_root_id,
            also_in_channel,
            thread_reply_count: 0,
            thread_last_reply_at: None,
            mentioned_user_ids,
            content,
            created_at: now,
            edited_at: None,
            deleted_at: None,
        })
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

    async fn edit(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        content: MessageContent,
    ) -> Result<Message, AppError> {
        let raw_now = OffsetDateTime::now_utc();
        let now = raw_now
            .replace_nanosecond(raw_now.nanosecond() / 1000 * 1000)
            .unwrap_or(raw_now);
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        // Match the send lock order: conversation, then community member, then message.
        let member = sqlx::query("SELECT c.id FROM conversations c JOIN conversation_members cm ON cm.conversation_id=c.id AND cm.user_id=$2 WHERE c.id=$1 FOR NO KEY UPDATE OF c")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if member.is_none() {
            return Err(AppError::NotFound);
        }
        enforce_community_timeout(&mut tx, conversation, caller).await?;
        let authorized = sqlx::query("SELECT m.id,m.content FROM messages m JOIN conversation_members cm ON cm.conversation_id=m.conversation_id AND cm.user_id=$1 WHERE m.id=$3 AND m.conversation_id=$2 AND m.deleted_at IS NULL AND (m.sender_id=$1 OR EXISTS(SELECT 1 FROM community_channels ch WHERE ch.conversation_id=m.conversation_id AND channel_has_permission($1,ch.id,256))) FOR UPDATE OF m")
            .bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(message.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let authorized = authorized.ok_or(AppError::NotFound)?;
        let existing_content: String = authorized.try_get("content").map_err(db_error)?;
        let normalized = content.as_str().trim().to_lowercase();
        let changed = normalized != existing_content.trim().to_lowercase();
        let spam_hash = if changed && !normalized.is_empty() {
            Sha256::digest(normalized.as_bytes()).to_vec()
        } else {
            Vec::new()
        };
        let mentioned_user_ids = resolve_mentions(&mut tx, conversation, content.as_str()).await?;
        if let Some((community, reason)) = check_community_spam(
            &mut tx,
            conversation,
            caller,
            mentioned_user_ids.len(),
            &spam_hash,
            false,
            Some(message),
        )
        .await?
        {
            record_spam_block(&mut tx, community, caller, conversation, reason).await?;
            tx.commit().await.map_err(db_error)?;
            return Err(AppError::SpamBlocked { reason });
        }
        let remember_private = check_private_duplicate(
            &mut tx,
            conversation,
            caller,
            &spam_hash,
            self.private_duplicate_limit,
            Some(message),
        )
        .await?;
        let updated = sqlx::query("UPDATE messages m SET content = $4, edited_at = $5 FROM conversation_members cm WHERE m.id = $3 AND m.conversation_id = $2 AND cm.conversation_id = m.conversation_id AND cm.user_id = $1 AND m.deleted_at IS NULL AND (m.sender_id = $1 OR EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = m.conversation_id AND channel_has_permission($1, ch.id, 256))) RETURNING m.id")
            .bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(message.as_uuid()).bind(content.as_str()).bind(now)
            .fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        if !spam_hash.is_empty() {
            sqlx::query("INSERT INTO community_spam_edit_history(community_id,actor_id,message_id,content_hash) SELECT ch.community_id,$1,$2,$3 FROM community_channels ch JOIN communities c ON c.id=ch.community_id WHERE ch.conversation_id=$4 AND c.spam_duplicate_limit>0 ON CONFLICT(community_id,actor_id,message_id,content_hash) DO UPDATE SET observed_at=clock_timestamp()")
                .bind(caller.as_uuid()).bind(message.as_uuid()).bind(&spam_hash).bind(conversation.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        }
        if remember_private {
            remember_private_hash(&mut tx, caller, message, &spam_hash).await?;
        }
        sqlx::query("DELETE FROM message_mentions WHERE message_id = $1")
            .bind(message.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        insert_mentions(&mut tx, message, conversation, &mentioned_user_ids).await?;
        let row = sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m WHERE m.id = $1")
            .bind(updated.try_get::<Uuid, _>("id").map_err(db_error)?)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        append_message_update_event(&mut tx, &row, "message.updated", now).await?;
        tx.commit().await.map_err(db_error)?;
        message_from_row(&row)
    }

    async fn delete(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
    ) -> Result<Message, AppError> {
        let raw_now = OffsetDateTime::now_utc();
        let now = raw_now
            .replace_nanosecond(raw_now.nanosecond() / 1000 * 1000)
            .unwrap_or(raw_now);
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let updated = sqlx::query("UPDATE messages m SET content = '[deleted]', deleted_at = $4 FROM conversation_members cm WHERE m.id = $3 AND m.conversation_id = $2 AND cm.conversation_id = m.conversation_id AND cm.user_id = $1 AND m.deleted_at IS NULL AND (m.sender_id = $1 OR EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = m.conversation_id AND channel_has_permission($1, ch.id, 256))) RETURNING m.id")
            .bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(message.as_uuid()).bind(now)
            .fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        sqlx::query("DELETE FROM pinned_messages WHERE conversation_id=$1 AND message_id=$2")
            .bind(conversation.as_uuid())
            .bind(message.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("DELETE FROM message_mentions WHERE message_id = $1")
            .bind(message.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let row = sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m WHERE m.id = $1")
            .bind(updated.try_get::<Uuid, _>("id").map_err(db_error)?)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if let Some(root) = row
            .try_get::<Option<Uuid>, _>("thread_root_id")
            .map_err(db_error)?
        {
            sqlx::query("SELECT id FROM messages WHERE id=$1 FOR UPDATE")
                .bind(root)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
            sqlx::query("UPDATE messages SET thread_reply_count=(SELECT count(*) FROM messages WHERE thread_root_id=$1 AND deleted_at IS NULL),thread_last_reply_at=(SELECT max(created_at) FROM messages WHERE thread_root_id=$1 AND deleted_at IS NULL) WHERE id=$1")
                .bind(root).execute(&mut *tx).await.map_err(db_error)?;
        }
        append_message_update_event(&mut tx, &row, "message.deleted", now).await?;
        tx.commit().await.map_err(db_error)?;
        message_from_row(&row)
    }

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
