//! Incoming webhooks.

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{TokenDigest, Webhook},
};
use rustchat_domain::{
    identity::{ChannelId, CommunityId, ConversationId, MessageId, UserId, WebhookId},
    message::{Message, MessageContent},
};
use sha2::{Digest, Sha256};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;
use crate::postgres::messages::{insert_mentions, resolve_mentions};
use rustchat_application::ports::CommunityWebhooks;

use super::PgCommunityRepository;

#[async_trait]
impl CommunityWebhooks for PgCommunityRepository {
    async fn create_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        name: String,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let id = Uuid::now_v7();
        // Only a text channel of this community, and only for a manager.
        let created = sqlx::query("INSERT INTO channel_webhooks (id, community_id, channel_id, name, token_digest, created_by, created_at) SELECT $1, ch.community_id, ch.id, $4, $5, $3, $6 FROM community_channels ch WHERE ch.id = $2 AND ch.community_id = $7 AND ch.channel_type = 'text' AND community_has_permission($3, ch.community_id, 4)")
            .bind(id).bind(channel.as_uuid()).bind(caller.as_uuid()).bind(&name).bind(token_digest.0.to_vec()).bind(now).bind(community.as_uuid())
            .execute(&mut *tx).await.map_err(db_error)?;
        if created.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'webhook.created',$4,$5)")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"webhook_id":id,"channel_id":channel.as_uuid(),"name":name})).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Webhook {
            id: WebhookId::from_uuid(id),
            community_id: community,
            channel_id: channel,
            name,
            created_by: Some(caller),
            created_at: now,
            last_used_at: None,
        })
    }

    async fn list_webhooks(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<Vec<Webhook>, AppError> {
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.id = $1 AND ch.community_id = $2 AND community_has_permission($3, ch.community_id, 4))")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT id, name, created_by, created_at, last_used_at FROM channel_webhooks WHERE channel_id = $1 ORDER BY created_at, id")
            .bind(channel.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter()
            .map(|row| {
                Ok(Webhook {
                    id: WebhookId::from_uuid(row.try_get("id").map_err(db_error)?),
                    community_id: community,
                    channel_id: channel,
                    name: row.try_get("name").map_err(db_error)?,
                    created_by: row
                        .try_get::<Option<Uuid>, _>("created_by")
                        .map_err(db_error)?
                        .map(UserId::from_uuid),
                    created_at: row.try_get("created_at").map_err(db_error)?,
                    last_used_at: row.try_get("last_used_at").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn delete_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let removed = sqlx::query("DELETE FROM channel_webhooks w USING community_channels ch WHERE w.id = $1 AND w.channel_id = $2 AND ch.id = w.channel_id AND ch.community_id = $3 AND community_has_permission($4, ch.community_id, 4)")
            .bind(webhook.as_uuid()).bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid())
            .execute(&mut *tx).await.map_err(db_error)?;
        if removed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'webhook.deleted',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"webhook_id":webhook.as_uuid(),"channel_id":channel.as_uuid()}))
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn rotate_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("UPDATE channel_webhooks w SET token_digest=$5 FROM community_channels ch WHERE w.id=$1 AND w.channel_id=$2 AND ch.id=w.channel_id AND ch.community_id=$3 AND community_has_permission($4,ch.community_id,4) RETURNING w.name,w.created_by,w.created_at,w.last_used_at")
            .bind(webhook.as_uuid()).bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(token_digest.0.to_vec()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'webhook.rotated',jsonb_build_object('webhook_id',$4::uuid,'channel_id',$5::uuid),$6)")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(webhook.as_uuid()).bind(channel.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        let result = Webhook {
            id: webhook,
            community_id: community,
            channel_id: channel,
            name: row.try_get("name").map_err(db_error)?,
            created_by: row
                .try_get::<Option<Uuid>, _>("created_by")
                .map_err(db_error)?
                .map(UserId::from_uuid),
            created_at: row.try_get("created_at").map_err(db_error)?,
            last_used_at: row.try_get("last_used_at").map_err(db_error)?,
        };
        tx.commit().await.map_err(db_error)?;
        Ok(result)
    }

    async fn verify_webhook(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
    ) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM channel_webhooks w JOIN community_channels ch ON ch.id = w.channel_id WHERE w.id = $1 AND w.token_digest = $2 AND ch.channel_type = 'text')")
            .bind(webhook.as_uuid())
            .bind(token_digest.0.to_vec())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)
    }

    async fn post_webhook_message(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
        content: MessageContent,
        allowed_mentions: Vec<UserId>,
        now: OffsetDateTime,
    ) -> Result<Message, AppError> {
        self.insert_webhook_message(webhook, token_digest, content, allowed_mentions, now)
            .await
    }
}

impl PgCommunityRepository {
    #[expect(clippy::too_many_lines, reason = "predates the limit")]
    async fn insert_webhook_message(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
        content: MessageContent,
        allowed_mentions: Vec<UserId>,
        now: OffsetDateTime,
    ) -> Result<Message, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let found = sqlx::query("SELECT w.name, ch.conversation_id, c.id AS community_id, c.spam_mention_limit, c.spam_duplicate_limit FROM channel_webhooks w JOIN community_channels ch ON ch.id = w.channel_id JOIN communities c ON c.id=ch.community_id WHERE w.id = $1 AND w.token_digest = $2 AND ch.channel_type = 'text' FOR UPDATE OF w")
            .bind(webhook.as_uuid()).bind(token_digest.0.to_vec()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let Some(found) = found else {
            return Err(AppError::NotFound);
        };
        let name: String = found.try_get("name").map_err(db_error)?;
        let conversation =
            ConversationId::from_uuid(found.try_get("conversation_id").map_err(db_error)?);
        let allowed_ids: Vec<Uuid> = allowed_mentions.iter().map(UserId::as_uuid).collect();
        let parsed = if allowed_ids.is_empty() {
            Vec::new()
        } else {
            resolve_mentions(&mut tx, conversation, content.as_str()).await?
        };
        let parsed_ids: Vec<Uuid> = parsed
            .iter()
            .map(UserId::as_uuid)
            .filter(|id| allowed_ids.contains(id))
            .collect();
        let recipients: Vec<Uuid> = sqlx::query_scalar("SELECT cm.user_id FROM conversation_members cm JOIN community_channels ch ON ch.conversation_id=cm.conversation_id WHERE cm.conversation_id=$1 AND cm.user_id=ANY($2) AND channel_has_permission(cm.user_id,ch.id,129) ORDER BY cm.user_id")
            .bind(conversation.as_uuid()).bind(&parsed_ids).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mention_limit: i32 = found.try_get("spam_mention_limit").map_err(db_error)?;
        let duplicate_limit: i32 = found.try_get("spam_duplicate_limit").map_err(db_error)?;
        let normalized = content.as_str().trim().to_lowercase();
        let spam_hash: Vec<u8> = if normalized.is_empty() {
            Vec::new()
        } else {
            Sha256::digest(normalized.as_bytes()).to_vec()
        };
        let duplicates: i64 = if duplicate_limit > 0 && !spam_hash.is_empty() {
            sqlx::query_scalar("SELECT count(*) FROM messages WHERE webhook_id=$1 AND spam_content_hash=$2 AND created_at>clock_timestamp()-interval '1 minute'")
                .bind(webhook.as_uuid()).bind(&spam_hash).fetch_one(&mut *tx).await.map_err(db_error)?
        } else {
            0
        };
        let reason = if mention_limit > 0 && recipients.len() > mention_limit as usize {
            Some("too many mentions in one message")
        } else if duplicate_limit > 0 && duplicates >= i64::from(duplicate_limit) {
            Some("repeated message limit reached; try again later")
        } else {
            None
        };
        if let Some(reason) = reason {
            let community: Uuid = found.try_get("community_id").map_err(db_error)?;
            let updated=sqlx::query("UPDATE community_audit_log SET details=jsonb_set(jsonb_set(details,'{count}',to_jsonb(COALESCE((details->>'count')::bigint,1)+1)),'{last_blocked_at}',to_jsonb(clock_timestamp())) WHERE id=(SELECT id FROM community_audit_log WHERE community_id=$1 AND event_type='spam.webhook_blocked' AND details->>'webhook_id'=$2::uuid::text AND details->>'reason'=$3 AND created_at>clock_timestamp()-interval '1 minute' ORDER BY created_at DESC,id DESC LIMIT 1)")
                .bind(community).bind(webhook.as_uuid()).bind(reason).execute(&mut *tx).await.map_err(db_error)?;
            if updated.rows_affected() == 0 {
                sqlx::query("INSERT INTO community_audit_log(id,community_id,event_type,details,created_at) VALUES($1,$2,'spam.webhook_blocked',jsonb_build_object('webhook_id',$3::uuid,'conversation_id',$4::uuid,'reason',$5::text,'count',1,'last_blocked_at',clock_timestamp()),clock_timestamp())")
                    .bind(Uuid::now_v7()).bind(community).bind(webhook.as_uuid()).bind(conversation.as_uuid()).bind(reason).execute(&mut *tx).await.map_err(db_error)?;
            }
            tx.commit().await.map_err(db_error)?;
            return Err(AppError::SpamBlocked { reason });
        }
        let now = now
            .replace_nanosecond(now.nanosecond() / 1000 * 1000)
            .unwrap_or(now);
        let sequence: i64 = sqlx::query_scalar("UPDATE conversations SET last_sequence = last_sequence + 1, last_message_at = GREATEST(last_message_at, $2) WHERE id = $1 RETURNING last_sequence")
            .bind(conversation.as_uuid()).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
        let id = MessageId::new();
        let client_message_id = Uuid::now_v7();
        let fingerprint: [u8; 32] = Sha256::digest(content.as_str().as_bytes()).into();
        sqlx::query("INSERT INTO messages (id, conversation_id, sequence, sender_id, webhook_id, webhook_name, client_message_id, content, request_fingerprint, created_at, spam_content_hash) VALUES ($1, $2, $3, NULL, $4, $5, $6, $7, $8, $9, $10)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(sequence).bind(webhook.as_uuid()).bind(&name).bind(client_message_id).bind(content.as_str()).bind(fingerprint.as_slice()).bind(now).bind(if spam_hash.is_empty() { None } else { Some(&spam_hash) })
            .execute(&mut *tx).await.map_err(db_error)?;
        let mentioned_user_ids: Vec<UserId> =
            recipients.iter().copied().map(UserId::from_uuid).collect();
        insert_mentions(&mut tx, id, conversation, &mentioned_user_ids).await?;
        for recipient in &recipients {
            sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,conversation_id,message_id,created_at) SELECT $1,$2,NULL,'mention',$3,$4,$3,$5 WHERE NOT EXISTS(SELECT 1 FROM conversation_notification_preferences p WHERE p.user_id=$2 AND p.conversation_id=$4 AND (p.muted OR (p.muted_until IS NOT NULL AND p.muted_until>now()) OR NOT p.mentions_enabled)) ON CONFLICT DO NOTHING")
                .bind(Uuid::now_v7()).bind(recipient).bind(id.as_uuid()).bind(conversation.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        }
        let payload = serde_json::json!({
            "type": "message.created",
            "version": 1,
            "event_id": id.as_uuid(),
            "conversation_id": conversation.as_uuid(),
            "sequence": sequence,
            "occurred_at": now.format(&time::format_description::well_known::Rfc3339).map_err(AppError::internal)?,
            "payload": { "message_id": id.as_uuid(), "sender_id": serde_json::Value::Null, "webhook_name": name, "client_message_id": client_message_id, "reply_to_message_id": serde_json::Value::Null, "mentioned_user_ids": recipients, "content": content.as_str() }
        });
        sqlx::query("INSERT INTO outbox_events (id, conversation_id, sequence, event_type, payload, created_at) VALUES ($1, $2, $3, 'message.created', $4, $5)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(sequence).bind(payload).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("UPDATE channel_webhooks SET last_used_at = $2 WHERE id = $1")
            .bind(webhook.as_uuid())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Message {
            id,
            conversation_id: conversation,
            sender_id: None,
            webhook_name: Some(name),
            sequence,
            client_message_id,
            reply_to_message_id: None,
            thread_root_id: None,
            also_in_channel: false,
            thread_reply_count: 0,
            thread_last_reply_at: None,
            mentioned_user_ids,
            content,
            created_at: now,
            edited_at: None,
            deleted_at: None,
        })
    }
}
