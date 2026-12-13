//! Sending, editing and deleting messages.

use std::collections::HashSet;

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    identity::{AttachmentId, ConversationId, MessageId, UserId},
    message::{Message, MessageContent},
};
use sha2::{Digest, Sha256};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::MessageWriting;

use super::{
    PgMessageRepository, append_message_update_event, check_community_spam,
    check_private_duplicate, enforce_channel_slow_mode, enforce_community_timeout,
    forum::{check_forum_rules, record_forum_message},
    insert_mentions, message_from_row, record_spam_block, remember_private_hash, resolve_mentions,
};

/// Makes a retry with another title a different request.
fn titled_fingerprint(body: [u8; 32], title: Option<&str>) -> [u8; 32] {
    let Some(title) = title else {
        return body;
    };
    let mut hash = Sha256::new();
    hash.update(b"rustchat-post-v1\0");
    hash.update(body);
    hash.update(title.as_bytes());
    hash.finalize().into()
}

#[async_trait]
impl MessageWriting for PgMessageRepository {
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
            post_title: None,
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
            post_title,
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
        let fingerprint = titled_fingerprint(fingerprint, post_title.as_deref());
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
            let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM messages m LEFT JOIN community_channels ch ON ch.conversation_id=m.conversation_id WHERE m.id=$1 AND m.conversation_id=$2 AND m.thread_root_id IS NULL AND (ch.id IS NULL OR (ch.channel_type IN ('text','forum') AND channel_has_permission($3,ch.id,129))))")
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
        check_forum_rules(&mut tx, conversation, thread_root_id, post_title.as_deref()).await?;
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
        record_forum_message(
            &mut tx,
            conversation,
            id,
            thread_root_id,
            post_title.as_deref(),
            now,
        )
        .await?;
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
        // A title is the author's words too, so deleting the post removes it.
        sqlx::query("UPDATE forum_posts SET title = 'Deleted post' WHERE message_id = $1")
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
}
