//! PostgreSQL implementations of the repository ports.
//!
//! All statements are parameterized; no SQL is built from user input.

use std::{collections::HashSet, time::Duration};

use crate::moderation;
use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{
        ActiveSession, AdminUser, AttachmentRepository, AuditEvent, AuditPage, AuditUser,
        CommunityNotificationPreferences, CommunityRepository, ConversationNotificationPreferences,
        ConversationRepository, CreateUserOutcome, DndSchedule, DraftSlot, EmailStatus,
        EncryptedSecret, FriendRequest, MessageRepository, MfaRepository, NewSession, NewUser,
        NotificationRecord, NotificationRepository, SessionRepository, SocialRepository,
        SocialUser, TokenDigest, TotpRecord, UserCredentials, UserRepository, VerifyEmailOutcome,
        WebPushSubscription, Webhook,
    },
};
use rustchat_domain::{
    attachment::Attachment,
    community::{Category, Channel, ChannelType, Community, Role},
    conversation::{Conversation, ConversationKind, ConversationName},
    identity::{
        AttachmentId, CategoryId, ChannelId, CommunityId, ConversationId, MessageId,
        ProfilePrivacy, ProfileVisibility, RoleId, Session, SessionId, User, UserId, UserProfile,
        Username, WebhookId,
    },
    message::{
        DeliveryCursor, Message, MessageContent, MessagePage, MessageReaction, ReactionEmoji,
        ReactionMutation, ReadCursor,
    },
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgPoolOptions, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

/// Open a bounded connection pool.
pub async fn connect(database_url: &str, max_connections: u32) -> Result<PgPool, AppError> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
        .map_err(db_error)
}

/// Check that the pool can acquire a connection and execute a lightweight query.
pub async fn ready(pool: &PgPool) -> bool {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(pool)
        .await
        .is_ok()
}

/// Whether the trigram index that makes message search fast exists. Search works
/// without it, only more slowly on large histories.
pub async fn search_index_present(pool: &PgPool) -> Result<bool, AppError> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_indexes WHERE indexname = 'messages_content_trgm_idx')",
    )
    .fetch_one(pool)
    .await
    .map_err(db_error)
}

/// Apply all pending migrations.
pub async fn migrate(pool: &PgPool) -> Result<(), AppError> {
    crate::MIGRATOR.run(pool).await.map_err(AppError::internal)
}

pub(crate) fn db_error(error: sqlx::Error) -> AppError {
    AppError::internal(error)
}

fn username_from(row: &PgRow, column: &str) -> Result<Username, AppError> {
    let raw: String = row.try_get(column).map_err(db_error)?;
    Username::parse(&raw).map_err(AppError::internal)
}

fn user_from(row: &PgRow, id: &str, username: &str, created_at: &str) -> Result<User, AppError> {
    Ok(User {
        id: UserId::from_uuid(row.try_get::<Uuid, _>(id).map_err(db_error)?),
        username: username_from(row, username)?,
        created_at: row
            .try_get::<OffsetDateTime, _>(created_at)
            .map_err(db_error)?,
    })
}

fn admin_user_from(row: &PgRow) -> Result<AdminUser, AppError> {
    Ok(AdminUser {
        user: user_from(row, "id", "username", "created_at")?,
        is_instance_admin: false,
        deactivated_at: row.try_get("deactivated_at").map_err(db_error)?,
        suspended_at: row.try_get("suspended_at").map_err(db_error)?,
        deleted_at: row.try_get("deleted_at").map_err(db_error)?,
    })
}

fn session_from(row: &PgRow) -> Result<Session, AppError> {
    Ok(Session {
        id: SessionId::from_uuid(row.try_get::<Uuid, _>("id").map_err(db_error)?),
        user_id: UserId::from_uuid(row.try_get::<Uuid, _>("user_id").map_err(db_error)?),
        created_at: row
            .try_get::<OffsetDateTime, _>("created_at")
            .map_err(db_error)?,
        expires_at: row
            .try_get::<OffsetDateTime, _>("expires_at")
            .map_err(db_error)?,
    })
}

/// TOTP secrets, recovery codes and login challenges for multi-factor authentication.
#[derive(Clone)]
pub struct PgMfaRepository {
    pool: PgPool,
}

impl PgMfaRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl MfaRepository for PgMfaRepository {
    async fn totp(&self, user_id: UserId) -> Result<Option<TotpRecord>, AppError> {
        let row = sqlx::query(
            "SELECT secret_ciphertext, secret_nonce, confirmed_at, last_used_step \
             FROM mfa_totp WHERE user_id = $1",
        )
        .bind(user_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.map(|row| {
            let nonce: Vec<u8> = row.try_get("secret_nonce").map_err(db_error)?;
            let confirmed_at: Option<OffsetDateTime> =
                row.try_get("confirmed_at").map_err(db_error)?;
            Ok(TotpRecord {
                secret: EncryptedSecret {
                    ciphertext: row.try_get("secret_ciphertext").map_err(db_error)?,
                    nonce: nonce.try_into().map_err(|_| {
                        AppError::internal("stored TOTP nonce has the wrong length")
                    })?,
                },
                confirmed: confirmed_at.is_some(),
                last_used_step: row.try_get("last_used_step").map_err(db_error)?,
            })
        })
        .transpose()
    }

    async fn begin_totp(
        &self,
        user_id: UserId,
        secret: &EncryptedSecret,
        now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "INSERT INTO mfa_totp (user_id, secret_ciphertext, secret_nonce, created_at) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (user_id) DO UPDATE \
                SET secret_ciphertext = EXCLUDED.secret_ciphertext, \
                    secret_nonce = EXCLUDED.secret_nonce, \
                    created_at = EXCLUDED.created_at \
                WHERE mfa_totp.confirmed_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(&secret.ciphertext)
        .bind(secret.nonce.as_slice())
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn confirm_totp(
        &self,
        user_id: UserId,
        step: i64,
        recovery_digests: &[TokenDigest],
        now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let confirmed = sqlx::query(
            "UPDATE mfa_totp SET confirmed_at = $3, last_used_step = $2 \
             WHERE user_id = $1 AND confirmed_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(step)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if confirmed.rows_affected() == 0 {
            return Ok(false);
        }
        replace_recovery_codes_in(&mut tx, user_id, recovery_digests, now).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }

    async fn use_totp_step(&self, user_id: UserId, step: i64) -> Result<bool, AppError> {
        // One atomic compare-and-set: of two concurrent requests presenting the same
        // code, only one moves the step forward.
        let result = sqlx::query(
            "UPDATE mfa_totp SET last_used_step = $2 \
             WHERE user_id = $1 AND confirmed_at IS NOT NULL \
               AND (last_used_step IS NULL OR last_used_step < $2)",
        )
        .bind(user_id.as_uuid())
        .bind(step)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn use_recovery_code(
        &self,
        user_id: UserId,
        digest: &TokenDigest,
        now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let result = sqlx::query(
            "UPDATE mfa_recovery_codes SET used_at = $3 \
             WHERE user_id = $1 AND code_digest = $2 AND used_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(digest.0.as_slice())
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn recovery_codes_remaining(&self, user_id: UserId) -> Result<u32, AppError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM mfa_recovery_codes WHERE user_id = $1 AND used_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    async fn replace_recovery_codes(
        &self,
        user_id: UserId,
        digests: &[TokenDigest],
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        replace_recovery_codes_in(&mut tx, user_id, digests, now).await?;
        tx.commit().await.map_err(db_error)
    }

    async fn disable_totp(&self, user_id: UserId) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        for statement in [
            "DELETE FROM mfa_challenges WHERE user_id = $1",
            "DELETE FROM mfa_recovery_codes WHERE user_id = $1",
            "DELETE FROM mfa_totp WHERE user_id = $1",
        ] {
            sqlx::query(statement)
                .bind(user_id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)
    }

    async fn create_challenge(
        &self,
        user_id: UserId,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        // Expired challenges, and all but the newest few of this user's, are discarded.
        sqlx::query("DELETE FROM mfa_challenges WHERE expires_at <= $1")
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query(
            "DELETE FROM mfa_challenges WHERE user_id = $1 AND id NOT IN \
             (SELECT id FROM mfa_challenges WHERE user_id = $1 ORDER BY created_at DESC, id DESC LIMIT 4)",
        )
        .bind(user_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            "INSERT INTO mfa_challenges (id, user_id, token_digest, created_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id.as_uuid())
        .bind(digest.0.as_slice())
        .bind(now)
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    async fn attempt_challenge(
        &self,
        digest: &TokenDigest,
        now: OffsetDateTime,
        max_attempts: i32,
    ) -> Result<Option<User>, AppError> {
        let row = sqlx::query(
            "UPDATE mfa_challenges c SET attempts = c.attempts + 1 \
             FROM users u \
             WHERE c.token_digest = $1 AND c.expires_at > $2 AND c.attempts < $3 \
               AND u.id = c.user_id \
               AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL \
             RETURNING u.id, u.username, u.created_at",
        )
        .bind(digest.0.as_slice())
        .bind(now)
        .bind(max_attempts)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        row.map(|row| user_from(&row, "id", "username", "created_at"))
            .transpose()
    }

    async fn delete_challenge(&self, digest: &TokenDigest) -> Result<(), AppError> {
        sqlx::query("DELETE FROM mfa_challenges WHERE token_digest = $1")
            .bind(digest.0.as_slice())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        Ok(())
    }
}

async fn replace_recovery_codes_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: UserId,
    digests: &[TokenDigest],
    now: OffsetDateTime,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM mfa_recovery_codes WHERE user_id = $1")
        .bind(user_id.as_uuid())
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    for digest in digests {
        sqlx::query(
            "INSERT INTO mfa_recovery_codes (id, user_id, code_digest, created_at) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id.as_uuid())
        .bind(digest.0.as_slice())
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    }
    Ok(())
}

/// Builds a page from rows fetched with one extra row to detect a following page.
fn audit_page(rows: &[PgRow], limit: usize) -> Result<AuditPage, AppError> {
    let mut events = Vec::with_capacity(rows.len().min(limit));
    for row in rows.iter().take(limit) {
        let named = |id_column: &str, name_column: &str| -> Result<Option<AuditUser>, AppError> {
            let id: Option<Uuid> = row.try_get(id_column).map_err(db_error)?;
            let name: Option<String> = row.try_get(name_column).map_err(db_error)?;
            Ok(id.zip(name).map(|(id, username)| AuditUser {
                id: UserId::from_uuid(id),
                username,
            }))
        };
        events.push(AuditEvent {
            id: rustchat_domain::identity::AuditEventId::from_uuid(
                row.try_get("id").map_err(db_error)?,
            ),
            event_type: row.try_get("event_type").map_err(db_error)?,
            actor: named("actor_user_id", "actor_username")?,
            target: named("target_user_id", "target_username")?,
            details: row.try_get("details").map_err(db_error)?,
            created_at: row.try_get("created_at").map_err(db_error)?,
        });
    }
    let next_cursor = (rows.len() > limit)
        .then(|| events.last().map(|event| event.id))
        .flatten();
    Ok(AuditPage {
        events,
        next_cursor,
    })
}

#[derive(Clone)]
pub struct PgNotificationRepository {
    pool: PgPool,
}
impl PgNotificationRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl NotificationRepository for PgNotificationRepository {
    async fn voice_call_history(
        &self,
        user: UserId,
        conversation: ConversationId,
        before: Option<(OffsetDateTime, Uuid)>,
        limit: usize,
    ) -> Result<rustchat_application::ports::VoiceCallHistoryPage, AppError> {
        use rustchat_application::ports::{
            VoiceCallHistory, VoiceCallHistoryPage, VoiceCallOutcome, VoiceCallParticipant,
        };
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=$1 AND user_id=$2)")
            .bind(conversation.as_uuid()).bind(user.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let take = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
        // Keyset paging on (created_at, id): rows newer than the cursor never
        // shift older pages, so new calls cannot duplicate or skip entries.
        let rows = sqlx::query("SELECT c.id,c.caller_id,u.username AS caller_username,c.created_at,c.connected_at,c.audio_ended_at,CASE WHEN c.caller_id=$2 THEN CASE WHEN EXISTS(SELECT 1 FROM voice_call_recipients a WHERE a.call_id=c.id AND a.response='accepted') THEN 'answered' WHEN EXISTS(SELECT 1 FROM voice_call_recipients a WHERE a.call_id=c.id AND a.response='pending') AND c.ended_at IS NULL AND c.expires_at>clock_timestamp() THEN 'calling' WHEN EXISTS(SELECT 1 FROM voice_call_recipients a WHERE a.call_id=c.id AND a.response='declined') THEN 'declined' ELSE 'unanswered' END ELSE CASE WHEN r.response='accepted' THEN 'answered' WHEN r.response='declined' THEN 'declined' WHEN c.ended_at IS NOT NULL OR c.expires_at<=clock_timestamp() THEN 'missed' ELSE 'calling' END END AS status FROM voice_call_invitations c JOIN users u ON u.id=c.caller_id LEFT JOIN voice_call_recipients r ON r.call_id=c.id AND r.user_id=$2 WHERE c.conversation_id=$1 AND (c.caller_id=$2 OR r.user_id IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$2 AND b.blocked_id=c.caller_id) OR (b.blocker_id=c.caller_id AND b.blocked_id=$2)) AND ($3::timestamptz IS NULL OR (c.created_at,c.id)<($3,$4)) ORDER BY c.created_at DESC,c.id DESC LIMIT $5")
            .bind(conversation.as_uuid()).bind(user.as_uuid())
            .bind(before.map(|(at, _)| at)).bind(before.map(|(_, id)| id)).bind(take)
            .fetch_all(&self.pool).await.map_err(db_error)?;
        let has_more = rows.len() > limit;
        let rows = &rows[..rows.len().min(limit)];
        let ids: Vec<Uuid> = rows
            .iter()
            .map(|row| row.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        // Recipient details are limited to current members the viewer has no
        // block relationship with, in either direction.
        let recipients = sqlx::query("SELECT r.call_id,r.user_id,u.username,r.response FROM voice_call_recipients r JOIN users u ON u.id=r.user_id JOIN conversation_members m ON m.conversation_id=$2 AND m.user_id=r.user_id WHERE r.call_id=ANY($1) AND u.deleted_at IS NULL AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$3 AND b.blocked_id=r.user_id) OR (b.blocker_id=r.user_id AND b.blocked_id=$3)) ORDER BY u.username,r.user_id")
            .bind(&ids).bind(conversation.as_uuid()).bind(user.as_uuid())
            .fetch_all(&self.pool).await.map_err(db_error)?;
        let mut outcomes: std::collections::HashMap<Uuid, VoiceCallOutcome> =
            std::collections::HashMap::new();
        for row in recipients {
            let call: Uuid = row.try_get("call_id").map_err(db_error)?;
            let response: String = row.try_get("response").map_err(db_error)?;
            let outcome = outcomes.entry(call).or_insert(VoiceCallOutcome {
                recipients: 0,
                accepted: Vec::new(),
                declined: 0,
                no_answer: 0,
            });
            outcome.recipients += 1;
            match response.as_str() {
                "accepted" => outcome.accepted.push(VoiceCallParticipant {
                    user_id: row.try_get("user_id").map_err(db_error)?,
                    username: row.try_get("username").map_err(db_error)?,
                }),
                "declined" => outcome.declined += 1,
                _ => outcome.no_answer += 1,
            }
        }
        let mut calls = Vec::with_capacity(rows.len());
        for row in rows {
            let id: Uuid = row.try_get("id").map_err(db_error)?;
            let connected_at: Option<OffsetDateTime> =
                row.try_get("connected_at").map_err(db_error)?;
            let audio_ended_at: Option<OffsetDateTime> =
                row.try_get("audio_ended_at").map_err(db_error)?;
            calls.push(VoiceCallHistory {
                id,
                caller_id: row.try_get("caller_id").map_err(db_error)?,
                caller_username: row.try_get("caller_username").map_err(db_error)?,
                status: row.try_get("status").map_err(db_error)?,
                created_at: row.try_get("created_at").map_err(db_error)?,
                connected_at,
                duration_secs: connected_at
                    .zip(audio_ended_at)
                    .map(|(start, end)| (end - start).whole_seconds().max(0)),
                outcome: outcomes.remove(&id).unwrap_or(VoiceCallOutcome {
                    recipients: 0,
                    accepted: Vec::new(),
                    declined: 0,
                    no_answer: 0,
                }),
            });
        }
        let next_cursor = if has_more {
            calls.last().map(|call| {
                let micros = call.created_at.unix_timestamp_nanos() / 1_000;
                format!("{micros}_{}", call.id)
            })
        } else {
            None
        };
        Ok(VoiceCallHistoryPage { calls, next_cursor })
    }

    async fn record_voice_room_event(
        &self,
        event: rustchat_application::ports::VoiceRoomEvent,
    ) -> Result<(), AppError> {
        use rustchat_application::ports::VoiceRoomEvent as Event;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        match event {
            Event::ParticipantJoined {
                conversation,
                user,
                at,
            } => {
                // Only the caller or a recipient who accepted can start or extend
                // a call's audio session; anyone else in the room is ignored.
                let call: Option<Uuid> = sqlx::query_scalar("SELECT c.id FROM voice_call_invitations c WHERE c.conversation_id=$1 AND c.audio_ended_at IS NULL AND (c.caller_id=$2 OR EXISTS(SELECT 1 FROM voice_call_recipients a WHERE a.call_id=c.id AND a.user_id=$2 AND a.response='accepted')) AND (c.connected_at IS NOT NULL OR $3<=c.expires_at+interval '2 minutes') ORDER BY c.created_at DESC,c.id DESC LIMIT 1 FOR UPDATE")
                    .bind(conversation.as_uuid()).bind(user.as_uuid()).bind(at)
                    .fetch_optional(&mut *tx).await.map_err(db_error)?;
                if let Some(call) = call {
                    sqlx::query("INSERT INTO voice_call_participants(call_id,user_id,joined_at) VALUES($1,$2,$3) ON CONFLICT(call_id,user_id) DO UPDATE SET left_at=NULL WHERE voice_call_participants.left_at IS NOT NULL AND $3>voice_call_participants.left_at")
                        .bind(call).bind(user.as_uuid()).bind(at).execute(&mut *tx).await.map_err(db_error)?;
                    sqlx::query("UPDATE voice_call_invitations c SET connected_at=GREATEST($2,c.created_at) WHERE c.id=$1 AND c.connected_at IS NULL AND (SELECT count(*) FROM voice_call_participants p WHERE p.call_id=c.id AND p.left_at IS NULL)>=2")
                        .bind(call).bind(at).execute(&mut *tx).await.map_err(db_error)?;
                }
            }
            Event::ParticipantLeft {
                conversation,
                user,
                at,
            } => {
                let call: Option<Uuid> = sqlx::query_scalar("SELECT c.id FROM voice_call_invitations c JOIN voice_call_participants p ON p.call_id=c.id AND p.user_id=$2 WHERE c.conversation_id=$1 AND c.audio_ended_at IS NULL AND p.left_at IS NULL ORDER BY c.created_at DESC,c.id DESC LIMIT 1 FOR UPDATE OF c")
                    .bind(conversation.as_uuid()).bind(user.as_uuid())
                    .fetch_optional(&mut *tx).await.map_err(db_error)?;
                if let Some(call) = call {
                    sqlx::query("UPDATE voice_call_participants SET left_at=GREATEST($3,joined_at) WHERE call_id=$1 AND user_id=$2 AND left_at IS NULL")
                        .bind(call).bind(user.as_uuid()).bind(at).execute(&mut *tx).await.map_err(db_error)?;
                    // The session lasts until the last participant leaves.
                    sqlx::query("UPDATE voice_call_invitations c SET audio_ended_at=GREATEST($2,c.connected_at) WHERE c.id=$1 AND c.connected_at IS NOT NULL AND c.audio_ended_at IS NULL AND NOT EXISTS(SELECT 1 FROM voice_call_participants p WHERE p.call_id=c.id AND p.left_at IS NULL)")
                        .bind(call).bind(at).execute(&mut *tx).await.map_err(db_error)?;
                }
            }
            Event::RoomFinished { conversation, at } => {
                sqlx::query("SELECT id FROM voice_call_invitations WHERE conversation_id=$1 AND audio_ended_at IS NULL FOR UPDATE")
                    .bind(conversation.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
                sqlx::query("UPDATE voice_call_participants p SET left_at=GREATEST($2,p.joined_at) FROM voice_call_invitations c WHERE p.call_id=c.id AND c.conversation_id=$1 AND c.audio_ended_at IS NULL AND p.left_at IS NULL")
                    .bind(conversation.as_uuid()).bind(at).execute(&mut *tx).await.map_err(db_error)?;
                sqlx::query("UPDATE voice_call_invitations SET audio_ended_at=GREATEST($2,connected_at) WHERE conversation_id=$1 AND connected_at IS NOT NULL AND audio_ended_at IS NULL")
                    .bind(conversation.as_uuid()).bind(at).execute(&mut *tx).await.map_err(db_error)?;
            }
        }
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn materialize_missed_calls(&self) -> Result<Vec<(Uuid, UserId)>, AppError> {
        let rows = sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,conversation_id,created_at) SELECT gen_random_uuid(),r.user_id,c.caller_id,'missed_call',c.id,c.conversation_id,LEAST(c.expires_at,COALESCE(c.ended_at,c.expires_at)) FROM voice_call_recipients r JOIN voice_call_invitations c ON c.id=r.call_id JOIN conversation_members m ON m.conversation_id=c.conversation_id AND m.user_id=r.user_id JOIN conversation_members caller ON caller.conversation_id=c.conversation_id AND caller.user_id=c.caller_id WHERE r.response IN ('pending','dismissed') AND (c.ended_at IS NOT NULL OR c.expires_at<=clock_timestamp()) AND c.created_at>now()-interval '7 days' AND NOT EXISTS(SELECT 1 FROM notifications n WHERE n.recipient_id=r.user_id AND n.kind='missed_call' AND n.source_id=c.id) AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=r.user_id AND b.blocked_id=c.caller_id) OR (b.blocker_id=c.caller_id AND b.blocked_id=r.user_id)) ORDER BY c.created_at LIMIT 200 ON CONFLICT DO NOTHING RETURNING source_id,recipient_id").fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok((
                    row.try_get("source_id").map_err(db_error)?,
                    UserId::from_uuid(row.try_get("recipient_id").map_err(db_error)?),
                ))
            })
            .collect()
    }
    async fn create_voice_call(
        &self,
        caller: UserId,
        conversation: ConversationId,
    ) -> Result<(Uuid, Vec<UserId>), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: Option<Uuid> = sqlx::query_scalar("SELECT c.id FROM conversations c JOIN conversation_members cm ON cm.conversation_id=c.id AND cm.user_id=$2 WHERE c.id=$1 AND NOT EXISTS(SELECT 1 FROM community_channels ch WHERE ch.conversation_id=c.id) FOR UPDATE OF c")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if allowed.is_none() {
            return Err(AppError::NotFound);
        }
        let recipients: Vec<Uuid> = sqlx::query_scalar("SELECT cm.user_id FROM conversation_members cm JOIN users u ON u.id=cm.user_id WHERE cm.conversation_id=$1 AND cm.user_id<>$2 AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$2 AND b.blocked_id=cm.user_id) OR (b.blocker_id=cm.user_id AND b.blocked_id=$2)) ORDER BY cm.user_id")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        if recipients.is_empty() {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE voice_call_invitations SET ended_at=expires_at WHERE conversation_id=$1 AND ended_at IS NULL AND expires_at<=clock_timestamp()")
            .bind(conversation.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        let id = Uuid::now_v7();
        let inserted = sqlx::query("INSERT INTO voice_call_invitations(id,conversation_id,caller_id,created_at,expires_at) VALUES($1,$2,$3,clock_timestamp(),clock_timestamp()+interval '45 seconds') ON CONFLICT DO NOTHING")
            .bind(id).bind(conversation.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        if inserted.rows_affected() == 0 {
            return Err(AppError::VoiceCallConflict);
        }
        sqlx::query(
            "INSERT INTO voice_call_recipients(call_id,user_id) SELECT $1, unnest($2::uuid[])",
        )
        .bind(id)
        .bind(&recipients)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok((id, recipients.into_iter().map(UserId::from_uuid).collect()))
    }

    async fn list_voice_calls(
        &self,
        user: UserId,
    ) -> Result<Vec<rustchat_application::ports::VoiceCallInvitation>, AppError> {
        let rows = sqlx::query("SELECT c.id,c.conversation_id,c.caller_id,u.username AS caller_username,c.created_at,c.expires_at,CASE WHEN c.ended_at IS NOT NULL OR c.expires_at<=clock_timestamp() THEN 'missed' ELSE 'pending' END AS response FROM voice_call_recipients r JOIN voice_call_invitations c ON c.id=r.call_id JOIN users u ON u.id=c.caller_id JOIN conversation_members m ON m.conversation_id=c.conversation_id AND m.user_id=r.user_id WHERE r.user_id=$1 AND r.response='pending' AND EXISTS(SELECT 1 FROM conversation_members caller_member WHERE caller_member.conversation_id=c.conversation_id AND caller_member.user_id=c.caller_id) AND c.created_at>now()-interval '7 days' AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=c.caller_id) OR (b.blocker_id=c.caller_id AND b.blocked_id=$1)) ORDER BY c.created_at DESC LIMIT 100")
            .bind(user.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter()
            .map(|r| {
                Ok(rustchat_application::ports::VoiceCallInvitation {
                    id: r.try_get("id").map_err(db_error)?,
                    conversation_id: r.try_get("conversation_id").map_err(db_error)?,
                    caller_id: r.try_get("caller_id").map_err(db_error)?,
                    caller_username: r.try_get("caller_username").map_err(db_error)?,
                    response: r.try_get("response").map_err(db_error)?,
                    created_at: r.try_get("created_at").map_err(db_error)?,
                    expires_at: r.try_get("expires_at").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn respond_voice_call(
        &self,
        user: UserId,
        call: Uuid,
        response: &str,
    ) -> Result<(ConversationId, UserId), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("SELECT id FROM voice_call_invitations WHERE id=$1 FOR UPDATE")
            .bind(call)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let row = sqlx::query("UPDATE voice_call_recipients r SET response=$3,responded_at=now() FROM voice_call_invitations c WHERE r.call_id=$1 AND r.user_id=$2 AND r.call_id=c.id AND r.response='pending' AND EXISTS(SELECT 1 FROM conversation_members m WHERE m.conversation_id=c.conversation_id AND m.user_id=$2) AND EXISTS(SELECT 1 FROM conversation_members caller_member WHERE caller_member.conversation_id=c.conversation_id AND caller_member.user_id=c.caller_id) AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$2 AND b.blocked_id=c.caller_id) OR (b.blocker_id=c.caller_id AND b.blocked_id=$2)) AND (($3 IN ('accepted','declined') AND c.ended_at IS NULL AND c.expires_at>clock_timestamp()) OR ($3='dismissed' AND (c.expires_at<=clock_timestamp() OR c.ended_at IS NOT NULL))) RETURNING c.conversation_id,c.caller_id")
            .bind(call).bind(user.as_uuid()).bind(response).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        if response == "declined" {
            sqlx::query("UPDATE voice_call_invitations SET ended_at=now() WHERE id=$1 AND ended_at IS NULL AND NOT EXISTS(SELECT 1 FROM voice_call_recipients WHERE call_id=$1 AND response IN ('pending','accepted'))").bind(call).execute(&mut *tx).await.map_err(db_error)?;
        }
        let result = (
            ConversationId::from_uuid(row.try_get("conversation_id").map_err(db_error)?),
            UserId::from_uuid(row.try_get("caller_id").map_err(db_error)?),
        );
        tx.commit().await.map_err(db_error)?;
        Ok(result)
    }

    async fn voice_call_progress(
        &self,
        user: UserId,
        call: Uuid,
    ) -> Result<rustchat_application::ports::VoiceCallProgress, AppError> {
        let row = sqlx::query("SELECT count(*) FILTER (WHERE r.response='pending')::bigint AS pending,count(*) FILTER (WHERE r.response='accepted')::bigint AS accepted,count(*) FILTER (WHERE r.response='declined')::bigint AS declined,c.expires_at<=clock_timestamp() AS expired,c.ended_at IS NOT NULL AS ended FROM voice_call_invitations c JOIN voice_call_recipients r ON r.call_id=c.id JOIN conversation_members m ON m.conversation_id=c.conversation_id AND m.user_id=$2 WHERE c.id=$1 AND c.caller_id=$2 GROUP BY c.id")
            .bind(call).bind(user.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok(rustchat_application::ports::VoiceCallProgress {
            pending: row.try_get("pending").map_err(db_error)?,
            accepted: row.try_get("accepted").map_err(db_error)?,
            declined: row.try_get("declined").map_err(db_error)?,
            expired: row.try_get("expired").map_err(db_error)?,
            ended: row.try_get("ended").map_err(db_error)?,
        })
    }

    async fn end_voice_call(&self, user: UserId, call: Uuid) -> Result<Vec<UserId>, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result = sqlx::query("UPDATE voice_call_invitations SET ended_at=now() WHERE id=$1 AND caller_id=$2 AND ended_at IS NULL AND expires_at>clock_timestamp()").bind(call).bind(user.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        let recipients: Vec<Uuid> =
            sqlx::query_scalar("SELECT user_id FROM voice_call_recipients WHERE call_id=$1")
                .bind(call)
                .fetch_all(&mut *tx)
                .await
                .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(recipients.into_iter().map(UserId::from_uuid).collect())
    }
    async fn list(
        &self,
        user: UserId,
        query: rustchat_application::ports::NotificationPageQuery,
    ) -> Result<Vec<NotificationRecord>, AppError> {
        let rows=sqlx::query("SELECT n.id,n.kind,n.actor_id,u.username AS actor_username,CASE WHEN tm.sender_id IS NULL AND channel_has_permission($1,ch.id,129) THEN tm.webhook_name END AS actor_webhook_name,n.conversation_id,n.message_id,tm.thread_root_id,COALESCE(n.community_id,ch.community_id) AS community_id,n.event_type,n.created_at,n.read_at FROM notifications n LEFT JOIN users u ON u.id=n.actor_id LEFT JOIN messages tm ON tm.id=n.message_id LEFT JOIN community_channels ch ON ch.conversation_id=n.conversation_id AND EXISTS (SELECT 1 FROM community_members cm WHERE cm.community_id=ch.community_id AND cm.user_id=$1) WHERE n.recipient_id=$1 AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=n.actor_id) OR (b.blocker_id=n.actor_id AND b.blocked_id=$1)) AND ($3::timestamptz IS NULL OR (n.created_at,n.id)<($3,$4)) AND ($5::boolean IS NULL OR (n.read_at IS NOT NULL)=$5) AND ($6::text IS NULL OR n.kind=$6) ORDER BY n.created_at DESC,n.id DESC LIMIT $2")
            .bind(user.as_uuid()).bind(i64::try_from(query.limit).unwrap_or(101)).bind(query.before.map(|v|v.0)).bind(query.before.map(|v|v.1)).bind(query.read).bind(query.kind).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(NotificationRecord {
                    id: r.try_get("id").map_err(db_error)?,
                    kind: r.try_get("kind").map_err(db_error)?,
                    actor_id: r.try_get("actor_id").map_err(db_error)?,
                    actor_username: r.try_get("actor_username").map_err(db_error)?,
                    actor_webhook_name: r.try_get("actor_webhook_name").map_err(db_error)?,
                    conversation_id: r.try_get("conversation_id").map_err(db_error)?,
                    message_id: r.try_get("message_id").map_err(db_error)?,
                    thread_root_id: r.try_get("thread_root_id").map_err(db_error)?,
                    community_id: r.try_get("community_id").map_err(db_error)?,
                    event_type: r.try_get("event_type").map_err(db_error)?,
                    created_at: r.try_get("created_at").map_err(db_error)?,
                    read_at: r.try_get("read_at").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn unread_count(&self, user: UserId) -> Result<i64, AppError> {
        sqlx::query_scalar("SELECT count(*) FROM notifications n WHERE n.recipient_id=$1 AND n.read_at IS NULL AND NOT EXISTS(SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=n.actor_id) OR (b.blocker_id=n.actor_id AND b.blocked_id=$1))")
            .bind(user.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)
    }
    async fn mark_read(&self, user: UserId, id: Uuid) -> Result<(), AppError> {
        let r=sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE recipient_id=$1 AND id=$2").bind(user.as_uuid()).bind(id).execute(&self.pool).await.map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }
    async fn mark_all_read(&self, user: UserId) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE notifications SET read_at=now() WHERE recipient_id=$1 AND read_at IS NULL",
        )
        .bind(user.as_uuid())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }
    async fn mark_selected_read(&self, user: UserId, ids: &[Uuid]) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result = sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE recipient_id=$1 AND id=ANY($2) AND (SELECT count(*) FROM notifications WHERE recipient_id=$1 AND id=ANY($2))=$3")
            .bind(user.as_uuid()).bind(ids).bind(ids.len() as i64).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() != ids.len() as u64 {
            return Err(AppError::NotFound);
        }
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
    async fn preferences(
        &self,
        user: UserId,
        conversation: ConversationId,
    ) -> Result<ConversationNotificationPreferences, AppError> {
        let row = sqlx::query("SELECT messages_enabled,mentions_enabled,muted,muted_until FROM conversation_notification_preferences WHERE user_id=$1 AND conversation_id=$2")
            .bind(user.as_uuid()).bind(conversation.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?;
        let (messages_enabled, mentions_enabled, muted, muted_until) = if let Some(row) = row {
            (
                row.try_get("messages_enabled").map_err(db_error)?,
                row.try_get("mentions_enabled").map_err(db_error)?,
                row.try_get("muted").map_err(db_error)?,
                row.try_get("muted_until").map_err(db_error)?,
            )
        } else {
            (true, true, false, None)
        };
        Ok(ConversationNotificationPreferences {
            conversation_id: conversation.as_uuid(),
            messages_enabled,
            mentions_enabled,
            muted,
            muted_until,
        })
    }
    async fn set_preferences(
        &self,
        user: UserId,
        conversation: ConversationId,
        messages_enabled: bool,
        mentions_enabled: bool,
        muted: bool,
        muted_until: Option<time::OffsetDateTime>,
    ) -> Result<ConversationNotificationPreferences, AppError> {
        sqlx::query("INSERT INTO conversation_notification_preferences(user_id,conversation_id,messages_enabled,mentions_enabled,muted,muted_until,updated_at) VALUES($1,$2,$3,$4,$5,$6,now()) ON CONFLICT(user_id,conversation_id) DO UPDATE SET messages_enabled=EXCLUDED.messages_enabled,mentions_enabled=EXCLUDED.mentions_enabled,muted=EXCLUDED.muted,muted_until=EXCLUDED.muted_until,updated_at=now()")
            .bind(user.as_uuid()).bind(conversation.as_uuid()).bind(messages_enabled).bind(mentions_enabled).bind(muted).bind(muted_until).execute(&self.pool).await.map_err(db_error)?;
        self.preferences(user, conversation).await
    }
    async fn dnd_schedule(&self, user: UserId) -> Result<DndSchedule, AppError> {
        let row = sqlx::query("SELECT enabled,start_time,end_time,timezone,weekdays FROM user_notification_dnd_schedules WHERE user_id=$1")
            .bind(user.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?;
        if let Some(row) = row {
            Ok(DndSchedule {
                enabled: row.try_get("enabled").map_err(db_error)?,
                start_time: row.try_get("start_time").map_err(db_error)?,
                end_time: row.try_get("end_time").map_err(db_error)?,
                timezone: row.try_get("timezone").map_err(db_error)?,
                weekdays: row.try_get("weekdays").map_err(db_error)?,
            })
        } else {
            Ok(DndSchedule {
                enabled: false,
                start_time: "22:00".into(),
                end_time: "08:00".into(),
                timezone: "UTC".into(),
                weekdays: vec![1, 2, 3, 4, 5, 6, 7],
            })
        }
    }
    async fn set_dnd_schedule(
        &self,
        user: UserId,
        schedule: DndSchedule,
    ) -> Result<DndSchedule, AppError> {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_timezone_names WHERE name=$1)")
                .bind(&schedule.timezone)
                .fetch_one(&self.pool)
                .await
                .map_err(db_error)?;
        if !exists {
            return Err(AppError::InvalidNotificationPreferences);
        }
        sqlx::query("INSERT INTO user_notification_dnd_schedules(user_id,enabled,start_time,end_time,timezone,weekdays,updated_at) VALUES($1,$2,$3,$4,$5,$6,now()) ON CONFLICT(user_id) DO UPDATE SET enabled=EXCLUDED.enabled,start_time=EXCLUDED.start_time,end_time=EXCLUDED.end_time,timezone=EXCLUDED.timezone,weekdays=EXCLUDED.weekdays,updated_at=now()")
            .bind(user.as_uuid()).bind(schedule.enabled).bind(&schedule.start_time).bind(&schedule.end_time).bind(&schedule.timezone).bind(&schedule.weekdays).execute(&self.pool).await.map_err(db_error)?;
        self.dnd_schedule(user).await
    }
    async fn create_community_event(
        &self,
        community: rustchat_domain::identity::CommunityId,
        actor: UserId,
        event_type: &str,
        source: Uuid,
    ) -> Result<Vec<(UserId, Uuid)>, AppError> {
        let rows = sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,community_id,event_type,created_at) SELECT gen_random_uuid(),target.user_id,$1,'community_event',$2,$3,$4,now() FROM community_members target LEFT JOIN community_notification_preferences pref ON pref.user_id=target.user_id AND pref.community_id=target.community_id WHERE target.community_id=$3 AND target.user_id<>$1 AND CASE WHEN $4 IN ('member_joined','member_left','member_removed') THEN COALESCE(pref.member_events_enabled,true) ELSE COALESCE(pref.channel_events_enabled,true) END ON CONFLICT DO NOTHING RETURNING recipient_id,source_id")
            .bind(actor.as_uuid()).bind(source).bind(community.as_uuid()).bind(event_type).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok((
                    UserId::from_uuid(row.try_get("recipient_id").map_err(db_error)?),
                    row.try_get("source_id").map_err(db_error)?,
                ))
            })
            .collect()
    }
    async fn community_preferences(
        &self,
        user: UserId,
        community: rustchat_domain::identity::CommunityId,
    ) -> Result<CommunityNotificationPreferences, AppError> {
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM community_members WHERE user_id=$1 AND community_id=$2)",
        )
        .bind(user.as_uuid())
        .bind(community.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        if !is_member {
            return Err(AppError::NotFound);
        }
        let row = sqlx::query("SELECT member_events_enabled,channel_events_enabled FROM community_notification_preferences WHERE user_id=$1 AND community_id=$2").bind(user.as_uuid()).bind(community.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?;
        let (member_events_enabled, channel_events_enabled) = if let Some(row) = row {
            (
                row.try_get("member_events_enabled").map_err(db_error)?,
                row.try_get("channel_events_enabled").map_err(db_error)?,
            )
        } else {
            (true, true)
        };
        Ok(CommunityNotificationPreferences {
            community_id: community.as_uuid(),
            member_events_enabled,
            channel_events_enabled,
        })
    }
    async fn set_community_preferences(
        &self,
        user: UserId,
        community: rustchat_domain::identity::CommunityId,
        member_events_enabled: bool,
        channel_events_enabled: bool,
    ) -> Result<CommunityNotificationPreferences, AppError> {
        let result = sqlx::query("INSERT INTO community_notification_preferences(user_id,community_id,member_events_enabled,channel_events_enabled,updated_at) SELECT $1,$2,$3,$4,now() WHERE EXISTS(SELECT 1 FROM community_members WHERE user_id=$1 AND community_id=$2) ON CONFLICT(user_id,community_id) DO UPDATE SET member_events_enabled=EXCLUDED.member_events_enabled,channel_events_enabled=EXCLUDED.channel_events_enabled,updated_at=now()")
            .bind(user.as_uuid()).bind(community.as_uuid()).bind(member_events_enabled).bind(channel_events_enabled).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        self.community_preferences(user, community).await
    }
    async fn save_push_subscription(
        &self,
        user: UserId,
        endpoint: &str,
        p256dh: &str,
        auth_secret: &str,
    ) -> Result<Uuid, AppError> {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM web_push_subscriptions WHERE user_id=$1 AND endpoint<>$2",
        )
        .bind(user.as_uuid())
        .bind(endpoint)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        if count >= 10 {
            return Err(AppError::WebPushSubscriptionLimit);
        }
        let id = Uuid::now_v7();
        let saved = sqlx::query_scalar::<_,Uuid>("INSERT INTO web_push_subscriptions(id,user_id,endpoint,p256dh,auth_secret) VALUES($1,$2,$3,$4,$5) ON CONFLICT(endpoint) DO UPDATE SET p256dh=EXCLUDED.p256dh,auth_secret=EXCLUDED.auth_secret,updated_at=now() WHERE web_push_subscriptions.user_id=EXCLUDED.user_id RETURNING id")
            .bind(id).bind(user.as_uuid()).bind(endpoint).bind(p256dh).bind(auth_secret).fetch_optional(&self.pool).await.map_err(db_error)?;
        saved.ok_or(AppError::SocialConflict)
    }
    async fn delete_push_subscription(
        &self,
        user: UserId,
        subscription: Uuid,
    ) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM web_push_subscriptions WHERE id=$1 AND user_id=$2")
            .bind(subscription)
            .bind(user.as_uuid())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }
    async fn push_subscriptions(&self, user: UserId) -> Result<Vec<WebPushSubscription>, AppError> {
        let rows = sqlx::query(
            "SELECT id,endpoint,p256dh,auth_secret FROM web_push_subscriptions WHERE user_id=$1",
        )
        .bind(user.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok(WebPushSubscription {
                    id: row.try_get("id").map_err(db_error)?,
                    endpoint: row.try_get("endpoint").map_err(db_error)?,
                    p256dh: row.try_get("p256dh").map_err(db_error)?,
                    auth_secret: row.try_get("auth_secret").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn is_in_dnd_schedule(&self, user: UserId) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_notification_dnd_schedules s CROSS JOIN LATERAL (SELECT now() AT TIME ZONE s.timezone AS local_now) l WHERE s.user_id=$1 AND s.enabled AND ((s.start_time::time < s.end_time::time AND extract(isodow FROM l.local_now)::int=ANY(s.weekdays) AND l.local_now::time>=s.start_time::time AND l.local_now::time<s.end_time::time) OR (s.start_time::time > s.end_time::time AND ((extract(isodow FROM l.local_now)::int=ANY(s.weekdays) AND l.local_now::time>=s.start_time::time) OR (((extract(isodow FROM l.local_now)::int+5)%7+1)=ANY(s.weekdays) AND l.local_now::time<s.end_time::time)))))").bind(user.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)
    }
    async fn notification_exists(
        &self,
        user: UserId,
        kind: &str,
        source: Uuid,
    ) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM notifications WHERE recipient_id=$1 AND kind=$2 AND source_id=$3)").bind(user.as_uuid()).bind(kind).bind(source).fetch_one(&self.pool).await.map_err(db_error)
    }
}

pub struct PgSocialRepository {
    pool: PgPool,
}
impl PgSocialRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SocialRepository for PgSocialRepository {
    async fn requests(&self, user: UserId, incoming: bool) -> Result<Vec<FriendRequest>, AppError> {
        let (owner, peer) = if incoming {
            ("recipient_id", "sender_id")
        } else {
            ("sender_id", "recipient_id")
        };
        let sql = format!(
            "SELECT r.id,r.created_at,u.id AS user_id,u.username FROM friend_requests r JOIN users u ON u.id=r.{peer} WHERE r.{owner}=$1 AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL ORDER BY r.created_at DESC,r.id DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(user.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(FriendRequest {
                    id: r.try_get("id").map_err(db_error)?,
                    user: SocialUser {
                        id: r.try_get("user_id").map_err(db_error)?,
                        username: r.try_get("username").map_err(db_error)?,
                    },
                    created_at: r.try_get("created_at").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn friends(&self, user: UserId) -> Result<Vec<SocialUser>, AppError> {
        let rows=sqlx::query("SELECT u.id,u.username FROM friendships f JOIN users u ON u.id=CASE WHEN f.user_low=$1 THEN f.user_high ELSE f.user_low END WHERE (f.user_low=$1 OR f.user_high=$1) AND u.deleted_at IS NULL ORDER BY u.username").bind(user.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(SocialUser {
                    id: r.try_get("id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn blocks(&self, user: UserId) -> Result<Vec<SocialUser>, AppError> {
        let rows=sqlx::query("SELECT u.id,u.username FROM user_blocks b JOIN users u ON u.id=b.blocked_id WHERE b.blocker_id=$1 AND u.deleted_at IS NULL ORDER BY u.username").bind(user.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(SocialUser {
                    id: r.try_get("id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn send_request(
        &self,
        sender: UserId,
        username: &Username,
    ) -> Result<(Uuid, UserId), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let target:Uuid=sqlx::query_scalar("SELECT u.id FROM users u JOIN user_profiles p ON p.user_id=u.id WHERE u.username=$1 AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL AND (p.discoverable OR EXISTS(SELECT 1 FROM conversation_members mine JOIN conversation_members theirs ON theirs.conversation_id=mine.conversation_id WHERE mine.user_id=$2 AND theirs.user_id=u.id))")
            .bind(username.as_str()).bind(sender.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        if target == sender.as_uuid() {
            return Err(AppError::InvalidConversationRequest);
        }
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (blocker_id=$1 AND blocked_id=$2) OR (blocker_id=$2 AND blocked_id=$1))").bind(sender.as_uuid()).bind(target).fetch_one(&mut *tx).await.map_err(db_error)?;
        if blocked {
            return Err(AppError::NotFound);
        }
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM friendships WHERE user_low=LEAST($1,$2) AND user_high=GREATEST($1,$2)) OR EXISTS(SELECT 1 FROM friend_requests WHERE (sender_id=$1 AND recipient_id=$2) OR (sender_id=$2 AND recipient_id=$1))").bind(sender.as_uuid()).bind(target).fetch_one(&mut *tx).await.map_err(db_error)?;
        if exists {
            return Err(AppError::SocialConflict);
        }
        let id = sqlx::query_scalar(
            "INSERT INTO friend_requests(sender_id,recipient_id) VALUES($1,$2) RETURNING id",
        )
        .bind(sender.as_uuid())
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,created_at) VALUES($1,$2,$3,'friend_request',$4,now()) ON CONFLICT DO NOTHING")
            .bind(Uuid::now_v7()).bind(target).bind(sender.as_uuid()).bind(id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok((id, UserId::from_uuid(target)))
    }
    async fn accept_request(&self, user: UserId, request: Uuid) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let sender: Uuid = sqlx::query_scalar(
            "DELETE FROM friend_requests WHERE id=$1 AND recipient_id=$2 RETURNING sender_id",
        )
        .bind(request)
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
        sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE recipient_id=$1 AND kind='friend_request' AND source_id=$2")
            .bind(user.as_uuid()).bind(request).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO friendships(user_low,user_high) VALUES(LEAST($1,$2),GREATEST($1,$2)) ON CONFLICT DO NOTHING").bind(user.as_uuid()).bind(sender).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn reject_request(&self, user: UserId, id: Uuid) -> Result<(), AppError> {
        self.remove_request(user, id, true).await
    }
    async fn cancel_request(&self, user: UserId, id: Uuid) -> Result<(), AppError> {
        self.remove_request(user, id, false).await
    }
    async fn remove_friend(&self, user: UserId, friend: UserId) -> Result<(), AppError> {
        let r = sqlx::query(
            "DELETE FROM friendships WHERE user_low=LEAST($1,$2) AND user_high=GREATEST($1,$2)",
        )
        .bind(user.as_uuid())
        .bind(friend.as_uuid())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }
    async fn block(&self, user: UserId, username: &Username) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let target:Uuid=sqlx::query_scalar("SELECT id FROM users WHERE username=$1 AND deleted_at IS NULL AND deactivated_at IS NULL AND suspended_at IS NULL").bind(username.as_str()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        if target == user.as_uuid() {
            return Err(AppError::InvalidConversationRequest);
        }
        sqlx::query(
            "INSERT INTO user_blocks(blocker_id,blocked_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
        )
        .bind(user.as_uuid())
        .bind(target)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            "DELETE FROM friendships WHERE user_low=LEAST($1,$2) AND user_high=GREATEST($1,$2)",
        )
        .bind(user.as_uuid())
        .bind(target)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("DELETE FROM friend_requests WHERE (sender_id=$1 AND recipient_id=$2) OR (sender_id=$2 AND recipient_id=$1)").bind(user.as_uuid()).bind(target).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE (recipient_id=$1 AND actor_id=$2) OR (recipient_id=$2 AND actor_id=$1)")
            .bind(user.as_uuid()).bind(target).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn unblock(&self, user: UserId, blocked: UserId) -> Result<(), AppError> {
        let r = sqlx::query("DELETE FROM user_blocks WHERE blocker_id=$1 AND blocked_id=$2")
            .bind(user.as_uuid())
            .bind(blocked.as_uuid())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }
}
impl PgSocialRepository {
    async fn remove_request(&self, user: UserId, id: Uuid, incoming: bool) -> Result<(), AppError> {
        let owner = if incoming {
            "recipient_id"
        } else {
            "sender_id"
        };
        let sql = format!("DELETE FROM friend_requests WHERE id=$1 AND {owner}=$2");
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let r = sqlx::query(&sql)
            .bind(id)
            .bind(user.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE kind='friend_request' AND source_id=$1")
            .bind(id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
}

pub struct PgUserRepository {
    pool: PgPool,
}

impl PgUserRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UserRepository for PgUserRepository {
    async fn create(&self, user: NewUser) -> Result<CreateUserOutcome, AppError> {
        // The unique constraint on `username` is the source of truth; a
        // concurrent duplicate registration loses here rather than in a
        // check-then-insert race.
        let result = sqlx::query(
            "WITH inserted_user AS (\
                 INSERT INTO users (id, username, email, password_hash, created_at) \
                 VALUES ($1, $2, $3, $4, $5) \
                 ON CONFLICT DO NOTHING \
                 RETURNING id, username\
             ) \
             INSERT INTO user_profiles (user_id, display_name) \
             SELECT id, username FROM inserted_user",
        )
        .bind(user.id.as_uuid())
        .bind(user.username.as_str())
        .bind(user.email.as_ref().map(|email| email.as_str()))
        .bind(&user.password_hash)
        .bind(user.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;

        if result.rows_affected() == 1 {
            return Ok(CreateUserOutcome::Created);
        }
        let username_taken: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = $1)")
                .bind(user.username.as_str())
                .fetch_one(&self.pool)
                .await
                .map_err(db_error)?;
        Ok(if username_taken {
            CreateUserOutcome::UsernameTaken
        } else {
            CreateUserOutcome::EmailTaken
        })
    }

    async fn find_credentials(
        &self,
        username: &Username,
    ) -> Result<Option<UserCredentials>, AppError> {
        let row = sqlx::query(
            "SELECT id, username, password_hash, created_at FROM users WHERE username = $1 AND deleted_at IS NULL AND suspended_at IS NULL",
        )
        .bind(username.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;

        row.map(|row| {
            Ok(UserCredentials {
                user: user_from(&row, "id", "username", "created_at")?,
                password_hash: row.try_get("password_hash").map_err(db_error)?,
            })
        })
        .transpose()
    }

    async fn find_discoverable(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<User>, AppError> {
        let row = sqlx::query("SELECT u.id, u.username, u.created_at FROM users u JOIN user_profiles p ON p.user_id = u.id WHERE u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL AND u.username = $2 AND (u.id = $1 OR p.discoverable OR EXISTS (SELECT 1 FROM conversation_members mine JOIN conversation_members theirs ON theirs.conversation_id = mine.conversation_id WHERE mine.user_id = $1 AND theirs.user_id = u.id)) AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=u.id) OR (b.blocker_id=u.id AND b.blocked_id=$1))")
            .bind(caller.as_uuid()).bind(username.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
        row.map(|row| user_from(&row, "id", "username", "created_at"))
            .transpose()
    }

    async fn find_profile_for_caller(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<UserProfile>, AppError> {
        let row = sqlx::query("SELECT u.id, u.username, p.display_name, p.bio, p.updated_at FROM users u JOIN user_profiles p ON p.user_id = u.id WHERE u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL AND u.username = $2 AND (u.id = $1 OR (p.discoverable AND p.profile_visibility = 'everyone') OR (p.profile_visibility = 'conversation_members' AND EXISTS (SELECT 1 FROM conversation_members mine JOIN conversation_members theirs ON theirs.conversation_id = mine.conversation_id WHERE mine.user_id = $1 AND theirs.user_id = u.id))) AND NOT EXISTS (SELECT 1 FROM user_blocks b WHERE (b.blocker_id=$1 AND b.blocked_id=u.id) OR (b.blocker_id=u.id AND b.blocked_id=$1))")
            .bind(caller.as_uuid()).bind(username.as_str()).fetch_optional(&self.pool).await.map_err(db_error)?;
        row.map(|row| {
            Ok(UserProfile {
                user_id: UserId::from_uuid(row.try_get("id").map_err(db_error)?),
                username: username_from(&row, "username")?,
                display_name: row.try_get("display_name").map_err(db_error)?,
                bio: row.try_get("bio").map_err(db_error)?,
                updated_at: row.try_get("updated_at").map_err(db_error)?,
            })
        })
        .transpose()
    }

    async fn get_privacy(&self, user_id: UserId) -> Result<ProfilePrivacy, AppError> {
        let row = sqlx::query(
            "SELECT discoverable, profile_visibility, presence_visible FROM user_profiles WHERE user_id = $1",
        )
        .bind(user_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
        let visibility: String = row.try_get("profile_visibility").map_err(db_error)?;
        Ok(ProfilePrivacy {
            discoverable: row.try_get("discoverable").map_err(db_error)?,
            visibility: match visibility.as_str() {
                "everyone" => ProfileVisibility::Everyone,
                "conversation_members" => ProfileVisibility::ConversationMembers,
                _ => return Err(AppError::internal("invalid stored profile visibility")),
            },
            presence_visible: row.try_get("presence_visible").map_err(db_error)?,
        })
    }

    async fn update_privacy(
        &self,
        user_id: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError> {
        let visibility = match privacy.visibility {
            ProfileVisibility::Everyone => "everyone",
            ProfileVisibility::ConversationMembers => "conversation_members",
        };
        let result = sqlx::query("UPDATE user_profiles SET discoverable = $2, profile_visibility = $3, presence_visible = $4 WHERE user_id = $1")
            .bind(user_id.as_uuid()).bind(privacy.discoverable).bind(visibility).bind(privacy.presence_visible).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(privacy)
    }

    async fn update_username(
        &self,
        user_id: UserId,
        username: &Username,
    ) -> Result<User, AppError> {
        let row = sqlx::query(
            "UPDATE users SET username = $2 WHERE id = $1 RETURNING id, username, created_at",
        )
        .bind(user_id.as_uuid())
        .bind(username.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| match &error {
            sqlx::Error::Database(db) if db.constraint() == Some("users_username_key") => {
                AppError::UsernameTaken
            }
            _ => db_error(error),
        })?
        .ok_or(AppError::NotFound)?;
        user_from(&row, "id", "username", "created_at")
    }

    async fn get_profile(&self, user_id: UserId) -> Result<UserProfile, AppError> {
        let row = sqlx::query("SELECT u.id, u.username, p.display_name, p.bio, p.updated_at FROM users u JOIN user_profiles p ON p.user_id = u.id WHERE u.id = $1 AND u.deleted_at IS NULL")
            .bind(user_id.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        Ok(UserProfile {
            user_id,
            username: username_from(&row, "username")?,
            display_name: row.try_get("display_name").map_err(db_error)?,
            bio: row.try_get("bio").map_err(db_error)?,
            updated_at: row.try_get("updated_at").map_err(db_error)?,
        })
    }

    async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
        now: OffsetDateTime,
    ) -> Result<UserProfile, AppError> {
        let result = sqlx::query("UPDATE user_profiles SET display_name = $2, bio = $3, updated_at = $4 WHERE user_id = $1")
            .bind(user_id.as_uuid())
            .bind(display_name)
            .bind(bio)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        self.get_profile(user_id).await
    }

    async fn deactivate_account(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM communities WHERE owner_id = $1)")
                .bind(user_id.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner {
            return Err(AppError::AccountOwnsCommunities);
        }
        let changed = sqlx::query(
            "UPDATE users SET deactivated_at = $2 WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query(
            "UPDATE sessions SET revoked_at = $2 WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    async fn delete_account(
        &self,
        user_id: UserId,
        tombstone_username: &Username,
        unusable_password_hash: &str,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM communities WHERE owner_id = $1)")
                .bind(user_id.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner {
            return Err(AppError::AccountOwnsCommunities);
        }
        let changed = sqlx::query("UPDATE users SET username = $2, email = NULL, email_verified_at = NULL, password_hash = $3, deactivated_at = $4, deleted_at = $4 WHERE id = $1 AND deleted_at IS NULL")
            .bind(user_id.as_uuid()).bind(tombstone_username.as_str()).bind(unusable_password_hash).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE user_profiles SET display_name = 'Deleted account', bio = '', discoverable = false, profile_visibility = 'conversation_members', updated_at = $2 WHERE user_id = $1")
            .bind(user_id.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query(
            "UPDATE sessions SET revoked_at = $2 WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("DELETE FROM conversation_members WHERE user_id = $1")
            .bind(user_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("DELETE FROM community_members WHERE user_id = $1")
            .bind(user_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("DELETE FROM account_tokens WHERE user_id = $1")
            .bind(user_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("DELETE FROM community_member_notes WHERE subject_id = $1")
            .bind(user_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    async fn issue_password_reset_token(
        &self,
        email: &rustchat_domain::identity::EmailAddress,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let user_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE email = $1 AND email_verified_at IS NOT NULL AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(email.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        let Some(user_id) = user_id else {
            tx.commit().await.map_err(db_error)?;
            return Ok(false);
        };
        sqlx::query(
            "UPDATE account_tokens SET used_at = $2 WHERE user_id = $1 AND purpose = 'password_reset' AND used_at IS NULL",
        )
        .bind(user_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("INSERT INTO account_tokens (id, user_id, token_digest, created_at, expires_at) VALUES ($1, $2, $3, $4, $5)")
            .bind(Uuid::now_v7())
            .bind(user_id)
            .bind(digest.0.to_vec())
            .bind(now)
            .bind(expires_at)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }

    async fn reset_password_with_token(
        &self,
        digest: TokenDigest,
        password_hash: String,
        now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("UPDATE account_tokens SET used_at = $2 WHERE token_digest = $1 AND purpose = 'password_reset' AND used_at IS NULL AND expires_at > $2 RETURNING user_id")
            .bind(digest.0.to_vec())
            .bind(now)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_error)?;
            return Ok(false);
        };
        let user_id: Uuid = row.try_get("user_id").map_err(db_error)?;
        let user_changed = sqlx::query("UPDATE users SET password_hash = $2, deactivated_at = NULL WHERE id = $1 AND deleted_at IS NULL")
            .bind(user_id)
            .bind(password_hash)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        if user_changed.rows_affected() == 0 {
            tx.rollback().await.map_err(db_error)?;
            return Ok(false);
        }
        sqlx::query(
            "UPDATE sessions SET revoked_at = $2 WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            "UPDATE account_tokens SET used_at = $2 WHERE user_id = $1 AND purpose = 'password_reset' AND used_at IS NULL",
        )
        .bind(user_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }

    async fn email_status(&self, user_id: UserId) -> Result<EmailStatus, AppError> {
        let row = sqlx::query(
            "SELECT email, email_verified_at FROM users WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
        let address: Option<String> = row.try_get("email").map_err(db_error)?;
        let verified_at: Option<OffsetDateTime> =
            row.try_get("email_verified_at").map_err(db_error)?;
        let address = address
            .map(|value| {
                rustchat_domain::identity::EmailAddress::parse(&value)
                    .map_err(|_| AppError::internal("stored email address is invalid"))
            })
            .transpose()?;
        Ok(EmailStatus {
            address,
            verified: verified_at.is_some(),
        })
    }

    async fn set_email(
        &self,
        user_id: UserId,
        email: Option<&rustchat_domain::identity::EmailAddress>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let changed = sqlx::query(
            "UPDATE users SET email = $2, email_verified_at = NULL WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .bind(email.map(|email| email.as_str()))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        // Links sent for the previous address must not work for the new one.
        sqlx::query("DELETE FROM account_tokens WHERE user_id = $1 AND used_at IS NULL")
            .bind(user_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    async fn issue_email_verification_token(
        &self,
        user_id: UserId,
        email: &rustchat_domain::identity::EmailAddress,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let current: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id = $1 AND email = $2 AND email_verified_at IS NULL AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(user_id.as_uuid())
        .bind(email.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        if current.is_none() {
            tx.commit().await.map_err(db_error)?;
            return Ok(false);
        }
        sqlx::query(
            "DELETE FROM account_tokens WHERE user_id = $1 AND purpose = 'email_verification' AND used_at IS NULL",
        )
        .bind(user_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            "INSERT INTO account_tokens (id, user_id, token_digest, created_at, expires_at, purpose, email) \
             VALUES ($1, $2, $3, $4, $5, 'email_verification', $6)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id.as_uuid())
        .bind(digest.0.to_vec())
        .bind(now)
        .bind(expires_at)
        .bind(email.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }

    async fn verify_email_with_token(
        &self,
        digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<VerifyEmailOutcome, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let token = sqlx::query(
            "UPDATE account_tokens SET used_at = $2 \
             WHERE token_digest = $1 AND purpose = 'email_verification' AND used_at IS NULL AND expires_at > $2 \
             RETURNING user_id, email",
        )
        .bind(digest.0.to_vec())
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        let Some(token) = token else {
            tx.commit().await.map_err(db_error)?;
            return Ok(VerifyEmailOutcome::Invalid);
        };
        let user_id: Uuid = token.try_get("user_id").map_err(db_error)?;
        let email: String = token.try_get("email").map_err(db_error)?;
        let updated = sqlx::query(
            "UPDATE users SET email_verified_at = $3 \
             WHERE id = $1 AND email = $2 AND email_verified_at IS NULL AND deleted_at IS NULL",
        )
        .bind(user_id)
        .bind(&email)
        .bind(now)
        .execute(&mut *tx)
        .await;
        match updated {
            Ok(result) if result.rows_affected() == 1 => {
                tx.commit().await.map_err(db_error)?;
                Ok(VerifyEmailOutcome::Verified)
            }
            // The account no longer holds this unverified address.
            Ok(_) => {
                tx.commit().await.map_err(db_error)?;
                Ok(VerifyEmailOutcome::Invalid)
            }
            // Another account verified the address first; the token stays unused.
            Err(sqlx::Error::Database(error)) if error.is_unique_violation() => {
                tx.rollback().await.map_err(db_error)?;
                Ok(VerifyEmailOutcome::AddressInUse)
            }
            Err(error) => Err(db_error(error)),
        }
    }

    async fn list_admin_audit(
        &self,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError> {
        let rows = sqlx::query(
            "SELECT a.id, a.event_type, a.created_at, a.details, \
                    a.actor_user_id, actor.username AS actor_username, \
                    a.target_user_id, target.username AS target_username \
             FROM instance_admin_audit_log a \
             LEFT JOIN users actor ON actor.id = a.actor_user_id \
             LEFT JOIN users target ON target.id = a.target_user_id \
             WHERE $1::uuid IS NULL \
                OR (a.created_at, a.id) < (SELECT created_at, id FROM instance_admin_audit_log WHERE id = $1) \
             ORDER BY a.created_at DESC, a.id DESC \
             LIMIT $2",
        )
        .bind(before.map(|id| id.as_uuid()))
        .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        audit_page(&rows, limit)
    }

    async fn list_admin_users(&self, limit: i64) -> Result<Vec<AdminUser>, AppError> {
        let rows = sqlx::query(
            "SELECT id, username, created_at, deactivated_at, suspended_at, deleted_at \
             FROM users ORDER BY created_at DESC, id DESC LIMIT $1",
        )
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.iter().map(admin_user_from).collect()
    }

    async fn set_user_suspended(
        &self,
        actor: UserId,
        target: UserId,
        suspended: bool,
        now: OffsetDateTime,
    ) -> Result<AdminUser, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query(
            "SELECT id, username, created_at, deactivated_at, suspended_at, deleted_at \
             FROM users WHERE id = $1 AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(target.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
        let current: Option<OffsetDateTime> = row.try_get("suspended_at").map_err(db_error)?;
        if suspended != current.is_some() {
            sqlx::query("UPDATE users SET suspended_at = $2 WHERE id = $1")
                .bind(target.as_uuid())
                .bind(suspended.then_some(now))
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
            if suspended {
                sqlx::query("DELETE FROM sessions WHERE user_id = $1")
                    .bind(target.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(db_error)?;
            }
            sqlx::query(
                "INSERT INTO instance_admin_audit_log (id, actor_user_id, target_user_id, event_type, created_at, details) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(Uuid::now_v7())
            .bind(actor.as_uuid())
            .bind(target.as_uuid())
            .bind(if suspended { "user.suspended" } else { "user.unsuspended" })
            .bind(now)
            .bind(serde_json::json!({"suspended": suspended}))
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        }
        let updated = sqlx::query(
            "SELECT id, username, created_at, deactivated_at, suspended_at, deleted_at \
             FROM users WHERE id = $1",
        )
        .bind(target.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        admin_user_from(&updated)
    }
}

#[derive(Clone)]
pub struct PgSessionRepository {
    pool: PgPool,
}

impl PgSessionRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SessionRepository for PgSessionRepository {
    async fn insert(&self, new: NewSession) -> Result<(), AppError> {
        let result = sqlx::query(
            "WITH active_user AS (UPDATE users SET deactivated_at = NULL WHERE id = $2 AND deleted_at IS NULL AND suspended_at IS NULL RETURNING id) \
             INSERT INTO sessions (id, user_id, token_digest, created_at, expires_at, last_seen_at, token_rotated_at) \
             SELECT $1, id, $3, $4, $5, $4, $4 FROM active_user",
        )
        .bind(new.session.id.as_uuid())
        .bind(new.session.user_id.as_uuid())
        .bind(new.token_digest.0.as_slice())
        .bind(new.session.created_at)
        .bind(new.session.expires_at)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::Unauthenticated);
        }
        Ok(())
    }

    async fn find_active(
        &self,
        digest: &TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Option<ActiveSession>, AppError> {
        // The previous token also matches while its rotation grace period lasts.
        let row = sqlx::query(
            "SELECT s.id, s.user_id, s.created_at, s.expires_at, s.last_seen_at, s.token_rotated_at, \
                    (s.token_digest <> $1) AS via_previous_token, \
                    u.username, u.created_at AS user_created_at \
             FROM sessions s JOIN users u ON u.id = s.user_id \
             WHERE (s.token_digest = $1 \
                    OR (s.previous_token_digest = $1 AND s.previous_token_valid_until > $2)) \
               AND s.revoked_at IS NULL AND s.expires_at > $2 \
               AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL",
        )
        .bind(digest.0.as_slice())
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;

        row.map(|row| {
            let session = session_from(&row)?;
            let user = User {
                id: session.user_id,
                username: username_from(&row, "username")?,
                created_at: row
                    .try_get::<OffsetDateTime, _>("user_created_at")
                    .map_err(db_error)?,
            };
            Ok(ActiveSession {
                session,
                user,
                last_seen_at: row
                    .try_get::<OffsetDateTime, _>("last_seen_at")
                    .map_err(db_error)?,
                token_rotated_at: row
                    .try_get::<OffsetDateTime, _>("token_rotated_at")
                    .map_err(db_error)?,
                via_previous_token: row
                    .try_get::<bool, _>("via_previous_token")
                    .map_err(db_error)?,
            })
        })
        .transpose()
    }

    async fn touch(&self, session_id: SessionId, now: OffsetDateTime) -> Result<(), AppError> {
        sqlx::query(
            "UPDATE sessions SET last_seen_at = $2 WHERE id = $1 AND revoked_at IS NULL AND last_seen_at < $2",
        )
        .bind(session_id.as_uuid())
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn rotate_token(
        &self,
        session_id: SessionId,
        old_digest: &TokenDigest,
        new_digest: &TokenDigest,
        now: OffsetDateTime,
        grace_until: OffsetDateTime,
    ) -> Result<bool, AppError> {
        // The compare-and-set on the current digest lets exactly one of several
        // concurrent requests rotate the session.
        let result = sqlx::query(
            "UPDATE sessions SET token_digest = $3, previous_token_digest = $2, \
                    previous_token_valid_until = $5, token_rotated_at = $4, last_seen_at = $4 \
             WHERE id = $1 AND token_digest = $2 AND revoked_at IS NULL",
        )
        .bind(session_id.as_uuid())
        .bind(old_digest.0.as_slice())
        .bind(new_digest.0.as_slice())
        .bind(now)
        .bind(grace_until)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn list_active(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<Vec<Session>, AppError> {
        let rows = sqlx::query(
            "SELECT id, user_id, created_at, expires_at FROM sessions \
             WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > $2 \
             ORDER BY created_at DESC, id DESC \
             LIMIT 100",
        )
        .bind(user_id.as_uuid())
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.iter().map(session_from).collect()
    }

    async fn revoke(
        &self,
        user_id: UserId,
        session_id: SessionId,
        now: OffsetDateTime,
    ) -> Result<bool, AppError> {
        // Scoped to the owner in the statement itself so a foreign session id
        // can never be revoked, regardless of caller checks.
        let result = sqlx::query(
            "UPDATE sessions SET revoked_at = $3 \
             WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
        )
        .bind(session_id.as_uuid())
        .bind(user_id.as_uuid())
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.rows_affected() == 1)
    }

    async fn update_password_and_revoke_other_sessions(
        &self,
        user_id: UserId,
        current_session_id: SessionId,
        password_hash: String,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let updated = sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
            .bind(user_id.as_uuid())
            .bind(password_hash)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        if updated.rows_affected() != 1 {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE sessions SET revoked_at = $3 WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL")
            .bind(user_id.as_uuid())
            .bind(current_session_id.as_uuid())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct PgConversationRepository {
    pool: PgPool,
}

impl PgConversationRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

async fn conversation_members(pool: &PgPool, id: Uuid) -> Result<Vec<UserId>, AppError> {
    let rows = sqlx::query(
        "SELECT user_id FROM conversation_members WHERE conversation_id = $1 ORDER BY user_id",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .map_err(db_error)?;
    rows.into_iter()
        .map(|row| {
            row.try_get::<Uuid, _>("user_id")
                .map(UserId::from_uuid)
                .map_err(db_error)
        })
        .collect()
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

#[derive(Clone)]
pub struct PgCommunityRepository {
    pool: PgPool,
}

impl PgCommunityRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn cleanup_expired_report_evidence(&self) -> Result<u64, AppError> {
        let result = sqlx::query("UPDATE community_reports SET evidence_content=NULL WHERE id IN (SELECT id FROM community_reports WHERE evidence_content IS NOT NULL AND created_at < now() - interval '90 days' ORDER BY created_at,id LIMIT 1000 FOR UPDATE SKIP LOCKED)")
            .execute(&self.pool).await.map_err(db_error)?;
        Ok(result.rows_affected())
    }
}

fn community_from(row: &PgRow) -> Result<Community, AppError> {
    let count: i64 = row.try_get("member_count").map_err(db_error)?;
    Ok(Community {
        id: CommunityId::from_uuid(row.try_get("id").map_err(db_error)?),
        owner_id: UserId::from_uuid(row.try_get("owner_id").map_err(db_error)?),
        name: row.try_get("name").map_err(db_error)?,
        description: row.try_get("description").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
        member_count: usize::try_from(count).unwrap_or(usize::MAX),
    })
}

fn channel_from(row: &PgRow) -> Result<Channel, AppError> {
    let category_id: Option<Uuid> = row.try_get("category_id").map_err(db_error)?;
    let channel_type: String = row.try_get("channel_type").map_err(db_error)?;
    Ok(Channel {
        id: ChannelId::from_uuid(row.try_get("id").map_err(db_error)?),
        community_id: CommunityId::from_uuid(row.try_get("community_id").map_err(db_error)?),
        conversation_id: ConversationId::from_uuid(
            row.try_get("conversation_id").map_err(db_error)?,
        ),
        category_id: category_id.map(CategoryId::from_uuid),
        channel_type: if channel_type == "voice" {
            ChannelType::Voice
        } else {
            ChannelType::Text
        },
        name: row.try_get("name").map_err(db_error)?,
        description: row.try_get("description").map_err(db_error)?,
        position: row.try_get("position").map_err(db_error)?,
        read_only: row.try_get("read_only").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
    })
}

fn category_from(row: &PgRow) -> Result<Category, AppError> {
    Ok(Category {
        id: CategoryId::from_uuid(row.try_get("id").map_err(db_error)?),
        community_id: CommunityId::from_uuid(row.try_get("community_id").map_err(db_error)?),
        name: row.try_get("name").map_err(db_error)?,
        position: row.try_get("position").map_err(db_error)?,
    })
}

fn role_from(row: &PgRow) -> Result<Role, AppError> {
    let permissions: i64 = row.try_get("permissions").map_err(db_error)?;
    Ok(Role {
        id: RoleId::from_uuid(row.try_get("id").map_err(db_error)?),
        community_id: CommunityId::from_uuid(row.try_get("community_id").map_err(db_error)?),
        name: row.try_get("name").map_err(db_error)?,
        position: row.try_get("position").map_err(db_error)?,
        permissions: u64::try_from(permissions).unwrap_or(0),
        is_default: row.try_get("is_default").map_err(db_error)?,
    })
}

#[async_trait]
impl CommunityRepository for PgCommunityRepository {
    async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<rustchat_application::ports::JoinControls, AppError> {
        let row = sqlx::query("SELECT join_limit,join_pause_seconds,joins_paused_until FROM communities WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok(rustchat_application::ports::JoinControls {
            join_limit: row.try_get("join_limit").map_err(db_error)?,
            pause_seconds: row.try_get("join_pause_seconds").map_err(db_error)?,
            paused_until: row.try_get("joins_paused_until").map_err(db_error)?,
        })
    }
    async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: rustchat_application::ports::JoinControls,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let updated = sqlx::query("UPDATE communities SET join_limit=$3,join_pause_seconds=$4,joins_paused_until=NULL WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.join_limit).bind(settings.pause_seconds).execute(&mut *tx).await.map_err(db_error)?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM community_join_attempts WHERE community_id=$1")
            .bind(community.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'join.settings_updated',jsonb_build_object('join_limit',$4::int,'pause_seconds',$5::int),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.join_limit).bind(settings.pause_seconds).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn get_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<rustchat_application::ports::SpamSettings, AppError> {
        let row = sqlx::query("SELECT spam_message_limit,spam_new_member_limit,spam_new_member_hours,spam_mention_limit,spam_duplicate_limit FROM communities WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok(rustchat_application::ports::SpamSettings {
            message_limit: row.try_get("spam_message_limit").map_err(db_error)?,
            new_member_limit: row.try_get("spam_new_member_limit").map_err(db_error)?,
            new_member_hours: row.try_get("spam_new_member_hours").map_err(db_error)?,
            mention_limit: row.try_get("spam_mention_limit").map_err(db_error)?,
            duplicate_limit: row.try_get("spam_duplicate_limit").map_err(db_error)?,
        })
    }
    async fn set_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: rustchat_application::ports::SpamSettings,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result = sqlx::query("UPDATE communities SET spam_message_limit=$3,spam_new_member_limit=$4,spam_new_member_hours=$5,spam_mention_limit=$6,spam_duplicate_limit=$7 WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.message_limit).bind(settings.new_member_limit).bind(settings.new_member_hours).bind(settings.mention_limit).bind(settings.duplicate_limit).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'spam.settings_updated',jsonb_build_object('message_limit',$4::int,'new_member_limit',$5::int,'new_member_hours',$6::int,'mention_limit',$7::int,'duplicate_limit',$8::int),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.message_limit).bind(settings.new_member_limit).bind(settings.new_member_hours).bind(settings.mention_limit).bind(settings.duplicate_limit).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError> {
        sqlx::query_scalar("SELECT slow_mode_seconds FROM community_channels WHERE id=$1 AND community_id=$2 AND channel_type='text' AND community_has_permission($3,$2,4)")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)
    }

    async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let changed = sqlx::query("UPDATE community_channels SET slow_mode_seconds=$4 WHERE id=$1 AND community_id=$2 AND channel_type='text' AND community_has_permission($3,$2,4)")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(seconds).execute(&mut *tx).await.map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'channel.slow_mode_updated',jsonb_build_object('channel_id',$4::uuid,'seconds',$5::integer),now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(channel.as_uuid()).bind(seconds).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
    async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        sqlx::query("SELECT id FROM community_roles WHERE community_id=$1 ORDER BY id FOR SHARE")
            .bind(community.as_uuid())
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT user_id FROM community_members WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        sqlx::query("SELECT role_id FROM community_member_roles WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id,role_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        let rank: Option<i32> = sqlx::query_scalar("SELECT COALESCE(min(r.position) FILTER (WHERE NOT r.is_default),2147483647) FROM community_members m LEFT JOIN community_member_roles mr ON mr.community_id=m.community_id AND mr.user_id=m.user_id LEFT JOIN community_roles r ON r.id=mr.role_id WHERE m.community_id=$1 AND m.user_id=$2 GROUP BY m.user_id").bind(community.as_uuid()).bind(member.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let rank = rank.ok_or(AppError::NotFound)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) AND $1<>$3 AND $3<>$4 AND ($1=$4 OR COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default),2147483647)<$5)").bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(owner).bind(rank).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_timeouts(community_id,user_id,created_by,created_at,expires_at,target_rank) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(community_id,user_id) DO UPDATE SET created_by=EXCLUDED.created_by,created_at=EXCLUDED.created_at,expires_at=EXCLUDED.expires_at,target_rank=EXCLUDED.target_rank").bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(now).bind(expires_at).bind(rank).execute(&mut *tx).await.map_err(db_error)?;
        let details =
            serde_json::json!({"user_id":member.as_uuid(),"expires_at":expires_at.to_string()});
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.timed_out',$4,$5)").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(details).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        let result = sqlx::query("DELETE FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=$2 AND community_has_permission($3,$1,16) AND ($3=$4 OR (t.target_rank=2147483647 AND EXISTS (SELECT 1 FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$1 AND mr.user_id=$3 AND NOT r.is_default)))").bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(owner).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.timeout_cleared',jsonb_build_object('user_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: rustchat_application::ports::TimeoutQuery,
    ) -> Result<rustchat_application::ports::TimeoutPage, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        use rustchat_application::ports::{CommunityTimeout, ReportCursor, TimeoutPage};
        let rows = sqlx::query("SELECT t.user_id,u.username,t.expires_at FROM community_timeouts t JOIN users u ON u.id=t.user_id WHERE t.community_id=$1 AND t.expires_at>$3 AND community_has_permission($2,t.community_id,16) AND ($4::int IS NULL OR t.expires_at <= $3 + $4 * interval '1 hour') AND strpos(lower(u.username),lower($5))>0 AND ($6::timestamptz IS NULL OR (t.expires_at,t.user_id)>($6,$7)) ORDER BY t.expires_at,t.user_id LIMIT $8")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(now).bind(query.within_hours).bind(&query.search).bind(query.after.map(|c| c.created_at)).bind(query.after.map(|c| c.id)).bind(i64::try_from(query.limit + 1).unwrap_or(101)).fetch_all(&self.pool).await.map_err(db_error)?;
        let more = rows.len() > query.limit;
        let timeouts = rows
            .iter()
            .take(query.limit)
            .map(|r| {
                Ok(CommunityTimeout {
                    user_id: r.try_get("user_id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                    expires_at: r.try_get("expires_at").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if more {
            timeouts.last().map(|timeout| ReportCursor {
                created_at: timeout.expires_at,
                id: timeout.user_id,
            })
        } else {
            None
        };
        Ok(TimeoutPage {
            timeouts,
            next_cursor,
        })
    }
    async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        // Keep role positions and existing assignments stable during the authority check.
        sqlx::query("SELECT id FROM community_roles WHERE community_id=$1 ORDER BY id FOR SHARE")
            .bind(community.as_uuid())
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT user_id FROM community_members WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        sqlx::query("SELECT role_id FROM community_member_roles WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id,role_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        let rank: Option<i32> = sqlx::query_scalar("SELECT COALESCE(min(r.position) FILTER (WHERE NOT r.is_default),2147483647) FROM community_members m LEFT JOIN community_member_roles mr ON mr.community_id=m.community_id AND mr.user_id=m.user_id LEFT JOIN community_roles r ON r.id=mr.role_id WHERE m.community_id=$1 AND m.user_id=$2 GROUP BY m.user_id")
            .bind(community.as_uuid()).bind(member.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let rank = rank.ok_or(AppError::NotFound)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) AND $1 <> $3 AND $3 <> $4 AND ($1=$4 OR COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default),2147483647) < $5)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(owner).bind(rank).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_bans(community_id,user_id,created_by,created_at,expires_at,target_rank) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(community_id,user_id) DO UPDATE SET created_by=EXCLUDED.created_by,created_at=EXCLUDED.created_at,expires_at=EXCLUDED.expires_at,target_rank=EXCLUDED.target_rank")
            .bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(now).bind(expires_at).bind(rank).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM conversation_members cm USING community_channels ch WHERE ch.conversation_id=cm.conversation_id AND ch.community_id=$1 AND cm.user_id=$2").bind(community.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM community_members WHERE community_id=$1 AND user_id=$2")
            .bind(community.as_uuid())
            .bind(member.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let details = serde_json::json!({"user_id":member.as_uuid(),"expires_at":expires_at.map(|v| v.to_string())});
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.banned',$4,$5)").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(details).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: rustchat_application::ports::BanQuery,
    ) -> Result<rustchat_application::ports::BanPage, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        use rustchat_application::ports::{BanKind, BanPage, CommunityBan, ReportCursor};
        let kind = match query.kind {
            BanKind::All => "all",
            BanKind::Permanent => "permanent",
            BanKind::Temporary => "temporary",
        };
        let rows = sqlx::query("SELECT b.user_id,u.username,b.created_at,b.expires_at FROM community_bans b JOIN users u ON u.id=b.user_id WHERE b.community_id=$1 AND (b.expires_at IS NULL OR b.expires_at>$3) AND community_has_permission($2,b.community_id,16) AND ($4::text='all' OR ($4='permanent' AND b.expires_at IS NULL) OR ($4='temporary' AND b.expires_at IS NOT NULL)) AND strpos(lower(u.username),lower($5))>0 AND ($6::timestamptz IS NULL OR (b.created_at,b.user_id)>($6,$7)) ORDER BY b.created_at,b.user_id LIMIT $8")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(now).bind(kind).bind(&query.search).bind(query.after.map(|c| c.created_at)).bind(query.after.map(|c| c.id)).bind(i64::try_from(query.limit + 1).unwrap_or(101)).fetch_all(&self.pool).await.map_err(db_error)?;
        let more = rows.len() > query.limit;
        let bans = rows
            .iter()
            .take(query.limit)
            .map(|r| {
                Ok(CommunityBan {
                    user_id: r.try_get("user_id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                    created_at: r.try_get("created_at").map_err(db_error)?,
                    expires_at: r.try_get("expires_at").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if more {
            bans.last().map(|ban| ReportCursor {
                created_at: ban.created_at,
                id: ban.user_id,
            })
        } else {
            None
        };
        Ok(BanPage { bans, next_cursor })
    }

    async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        let result = sqlx::query("DELETE FROM community_bans b WHERE b.community_id=$1 AND b.user_id=$2 AND community_has_permission($3,$1,16) AND ($3=$4 OR (b.target_rank=2147483647 AND EXISTS (SELECT 1 FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$1 AND mr.user_id=$3 AND NOT r.is_default)))")
            .bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(owner).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.unbanned',jsonb_build_object('user_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
    async fn create_report(
        &self,
        caller: UserId,
        community: CommunityId,
        target_user: Option<UserId>,
        target_message: Option<MessageId>,
        reason: &str,
    ) -> Result<(), AppError> {
        let result = sqlx::query("INSERT INTO community_reports (id, community_id, reporter_id, target_user_id, target_message_id, target_kind, reason, evidence_channel_id, evidence_content) SELECT $1,$2,$3,$4,$5,CASE WHEN $4::uuid IS NULL THEN 'message' ELSE 'user' END,$6,(SELECT c.id FROM messages m JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE m.id=$5 AND c.community_id=$2 AND channel_has_permission($3,c.id,129)),(SELECT m.content FROM messages m JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE m.id=$5 AND c.community_id=$2 AND m.deleted_at IS NULL AND channel_has_permission($3,c.id,129)) WHERE EXISTS (SELECT 1 FROM community_members WHERE community_id=$2 AND user_id=$3) AND (($4::uuid IS NOT NULL AND EXISTS (SELECT 1 FROM community_members WHERE community_id=$2 AND user_id=$4)) OR ($5::uuid IS NOT NULL AND EXISTS (SELECT 1 FROM messages m JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE m.id=$5 AND c.community_id=$2 AND channel_has_permission($3,c.id,129))))")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(target_user.map(|v| v.as_uuid())).bind(target_message.map(|v| v.as_uuid())).bind(reason).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn moderation_history(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        query: rustchat_application::ports::ModerationHistoryQuery,
    ) -> Result<rustchat_application::ports::ModerationHistoryPage, AppError> {
        moderation::history(&self.pool, caller, community, member, query).await
    }

    async fn search_moderation_subjects(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: rustchat_application::ports::ModerationSubjectQuery,
    ) -> Result<rustchat_application::ports::ModerationSubjectPage, AppError> {
        moderation::search_subjects(&self.pool, caller, community, now, query).await
    }

    async fn repeat_offenders(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        since: OffsetDateTime,
        before: Option<rustchat_application::ports::ReportCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::RepeatOffenderPage, AppError> {
        moderation::repeat_offenders(&self.pool, caller, community, now, since, before, limit).await
    }

    async fn get_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<rustchat_application::ports::EscalationSettings, AppError> {
        moderation::escalation_settings(&self.pool, caller, community).await
    }

    async fn set_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: rustchat_application::ports::EscalationSettings,
    ) -> Result<(), AppError> {
        moderation::set_escalation_settings(&self.pool, caller, community, settings).await
    }

    async fn escalation_suggestions(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
    ) -> Result<rustchat_application::ports::EscalationSuggestions, AppError> {
        moderation::escalation_suggestions(&self.pool, caller, community, now).await
    }

    async fn dismiss_escalation_suggestion(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        moderation::dismiss_suggestion(&self.pool, caller, community, member, now).await
    }

    async fn list_member_notes(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        before: Option<rustchat_application::ports::ReportCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::MemberNotePage, AppError> {
        moderation::list_notes(&self.pool, caller, community, subject, before, limit).await
    }

    async fn add_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: Uuid,
        body: &str,
    ) -> Result<(), AppError> {
        moderation::add_note(&self.pool, caller, community, subject, note, body).await
    }

    async fn delete_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: Uuid,
    ) -> Result<(), AppError> {
        moderation::delete_note(&self.pool, caller, community, subject, note).await
    }

    async fn list_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        query: rustchat_application::ports::ReportQuery,
    ) -> Result<rustchat_application::ports::ReportPage, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        use rustchat_application::ports::{ReportCursor, ReportKind, ReportPage, ReportStatus};
        let status = match query.status {
            ReportStatus::Open => "open",
            ReportStatus::Resolved => "resolved",
            ReportStatus::All => "all",
        };
        let kind = query.kind.map(|kind| match kind {
            ReportKind::User => "user",
            ReportKind::Message => "message",
        });
        let rows = sqlx::query("SELECT r.id, r.reporter_id, r.target_user_id, r.target_message_id, r.target_kind, r.reason, r.created_at, r.resolved_at, r.resolved_by, r.resolution, u.username AS target_username, CASE WHEN channel_has_permission($2,c.id,129) THEN c.name END AS channel_name, CASE WHEN channel_has_permission($2,c.id,129) AND m.deleted_at IS NULL THEN m.content END AS message_content, CASE WHEN r.created_at >= now() - interval '90 days' AND channel_has_permission($2,r.evidence_channel_id,129) THEN r.evidence_content END AS evidence_content FROM community_reports r LEFT JOIN users u ON u.id=r.target_user_id LEFT JOIN messages m ON m.id=r.target_message_id LEFT JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE r.community_id=$1 AND community_has_permission($2,r.community_id,16) AND ($3::text='all' OR ($3='open' AND r.resolved_at IS NULL) OR ($3='resolved' AND r.resolved_at IS NOT NULL)) AND ($4::text IS NULL OR r.target_kind=$4) AND ($5::timestamptz IS NULL OR (r.created_at,r.id)>($5,$6)) ORDER BY r.created_at,r.id LIMIT $7")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(status).bind(kind).bind(query.after.map(|cursor| cursor.created_at)).bind(query.after.map(|cursor| cursor.id)).bind(i64::try_from(query.limit.saturating_add(1)).unwrap_or(i64::MAX)).fetch_all(&self.pool).await.map_err(db_error)?;
        let has_more = rows.len() > query.limit;
        let reports = rows
            .iter()
            .take(query.limit)
            .map(|r| {
                Ok(rustchat_application::ports::CommunityReport {
                    id: r.try_get("id").map_err(db_error)?,
                    reporter_id: r.try_get("reporter_id").map_err(db_error)?,
                    target_user_id: r.try_get("target_user_id").map_err(db_error)?,
                    target_message_id: r.try_get("target_message_id").map_err(db_error)?,
                    target_kind: r.try_get("target_kind").map_err(db_error)?,
                    target_username: r.try_get("target_username").map_err(db_error)?,
                    channel_name: r.try_get("channel_name").map_err(db_error)?,
                    message_content: r.try_get("message_content").map_err(db_error)?,
                    evidence_content: r.try_get("evidence_content").map_err(db_error)?,
                    reason: r.try_get("reason").map_err(db_error)?,
                    created_at: r.try_get("created_at").map_err(db_error)?,
                    resolved_at: r.try_get("resolved_at").map_err(db_error)?,
                    resolved_by: r.try_get("resolved_by").map_err(db_error)?,
                    resolution: r.try_get("resolution").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if has_more {
            reports.last().map(|report| ReportCursor {
                created_at: report.created_at,
                id: report.id,
            })
        } else {
            None
        };
        Ok(ReportPage {
            reports,
            next_cursor,
        })
    }

    async fn bulk_resolve_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        reports: &[Uuid],
        resolution: &str,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        // Lock in a stable order so overlapping bulk actions do not deadlock.
        let found: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM community_reports WHERE community_id=$1 AND id=ANY($2) AND resolved_at IS NULL AND community_has_permission($3,$1,16) ORDER BY id FOR UPDATE")
            .bind(community.as_uuid()).bind(reports).bind(caller.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        if found.len() != reports.len() {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE community_reports SET resolved_at=now(),resolved_by=$1,resolution=$3 WHERE community_id=$2 AND id=ANY($4)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(resolution).bind(&found).execute(&mut *tx).await.map_err(db_error)?;
        for report in found {
            sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'report.resolved',jsonb_build_object('report_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(report).execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)
    }

    async fn resolve_report(
        &self,
        caller: UserId,
        community: CommunityId,
        report: Uuid,
        resolution: &str,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let updated = sqlx::query("UPDATE community_reports SET resolved_at=now(), resolved_by=$1, resolution=$4 WHERE id=$3 AND community_id=$2 AND resolved_at IS NULL AND community_has_permission($1,$2,16)").bind(caller.as_uuid()).bind(community.as_uuid()).bind(report).bind(resolution).execute(&mut *tx).await.map_err(db_error)?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'report.resolved',jsonb_build_object('report_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(report).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_audit(
        &self,
        caller: UserId,
        community: CommunityId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError> {
        // 2 = MANAGE_COMMUNITY. Hidden from anyone without it, like other management reads.
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 2)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query(
            "SELECT a.id, a.event_type, a.created_at, a.details, \
                    a.actor_id AS actor_user_id, actor.username AS actor_username, \
                    NULL::uuid AS target_user_id, NULL::text AS target_username \
             FROM community_audit_log a \
             LEFT JOIN users actor ON actor.id = a.actor_id \
             WHERE a.community_id = $2 \
               AND ($1::uuid IS NULL \
                    OR (a.created_at, a.id) < (SELECT created_at, id FROM community_audit_log WHERE id = $1)) \
             ORDER BY a.created_at DESC, a.id DESC \
             LIMIT $3",
        )
        .bind(before.map(|id| id.as_uuid()))
        .bind(community.as_uuid())
        .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        audit_page(&rows, limit)
    }

    async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
        now: OffsetDateTime,
    ) -> Result<Community, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO communities (id, owner_id, name, description, created_at) VALUES ($1, $2, $3, $4, $5)")
            .bind(id).bind(owner.as_uuid()).bind(name).bind(description).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query(
            "INSERT INTO community_members (community_id, user_id, joined_at) VALUES ($1, $2, $3)",
        )
        .bind(id)
        .bind(owner.as_uuid())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        let default_role = Uuid::now_v7();
        sqlx::query("INSERT INTO community_roles (id, community_id, name, position, permissions, is_default) VALUES ($1, $2, 'everyone', 0, 705, true)")
            .bind(default_role).bind(id).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO community_member_roles (community_id, user_id, role_id) VALUES ($1, $2, $3)")
            .bind(id).bind(owner.as_uuid()).bind(default_role).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Community {
            id: CommunityId::from_uuid(id),
            owner_id: owner,
            name: name.to_owned(),
            description: description.to_owned(),
            created_at: now,
            member_count: 1,
        })
    }

    async fn list_for_member(&self, caller: UserId) -> Result<Vec<Community>, AppError> {
        let rows = sqlx::query("SELECT c.id, c.owner_id, c.name, c.description, c.created_at, count(m.user_id)::bigint AS member_count FROM communities c JOIN community_members access ON access.community_id = c.id AND access.user_id = $1 JOIN community_members m ON m.community_id = c.id GROUP BY c.id ORDER BY c.created_at, c.id")
            .bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(community_from).collect()
    }

    async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("UPDATE communities c SET name=$3, description=$4 WHERE c.id=$1 AND community_has_permission($2,c.id,2) RETURNING c.id,c.owner_id,c.name,c.description,c.created_at,(SELECT count(*)::bigint FROM community_members m WHERE m.community_id=c.id) AS member_count")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(name).bind(description).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'settings.updated',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"name":name,"description":description})).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        community_from(&row)
    }

    async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Option<Uuid> =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner != Some(caller.as_uuid()) {
            return Err(AppError::NotFound);
        }
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM community_members WHERE community_id=$1 AND user_id=$2)",
        )
        .bind(community.as_uuid())
        .bind(new_owner.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if !member {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'ownership.transferred',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"previous_owner":caller.as_uuid(),"new_owner":new_owner.as_uuid()})).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("UPDATE communities SET owner_id=$2 WHERE id=$1")
            .bind(community.as_uuid())
            .bind(new_owner.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Option<Uuid> =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner != Some(caller.as_uuid()) {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,created_at) VALUES($1,$2,$3,'community.deleted',now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM conversations WHERE id IN (SELECT conversation_id FROM community_channels WHERE community_id=$1)")
            .bind(community.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM communities WHERE id=$1")
            .bind(community.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn members(&self, caller: UserId, community: CommunityId) -> Result<Vec<User>, AppError> {
        let rows = sqlx::query("SELECT u.id, u.username, u.created_at FROM users u JOIN community_members target ON target.user_id = u.id JOIN community_members access ON access.community_id = target.community_id AND access.user_id = $2 WHERE target.community_id = $1 ORDER BY u.username")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        if rows.is_empty() {
            return Err(AppError::NotFound);
        }
        rows.iter()
            .map(|row| user_from(row, "id", "username", "created_at"))
            .collect()
    }

    async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        query: rustchat_application::ports::CommunityMemberQuery,
    ) -> Result<rustchat_application::ports::CommunityMemberPage, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let can_manage: Option<bool> = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) FROM community_members WHERE community_id=$2 AND user_id=$1")
            .bind(caller.as_uuid()).bind(community.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let can_manage = can_manage.ok_or(AppError::NotFound)?;
        if query.timed_out && !can_manage {
            return Err(AppError::NotFound);
        }
        let pattern = format!(
            "%{}%",
            rustchat_application::search::escape_like(&query.search)
        );
        let rows = sqlx::query("SELECT u.id,u.username,u.created_at,CASE WHEN $3 AND community_has_permission($2,$1,16) THEN EXISTS(SELECT 1 FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=u.id AND t.expires_at>now()) ELSE NULL END AS timed_out FROM community_members m JOIN users u ON u.id=m.user_id WHERE m.community_id=$1 AND EXISTS(SELECT 1 FROM community_members access WHERE access.community_id=$1 AND access.user_id=$2) AND u.username ILIKE $4 AND ($5::uuid IS NULL OR EXISTS(SELECT 1 FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id AND r.community_id=mr.community_id WHERE mr.community_id=$1 AND mr.user_id=u.id AND r.id=$5)) AND (NOT $6 OR (community_has_permission($2,$1,16) AND EXISTS(SELECT 1 FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=u.id AND t.expires_at>now()))) AND ($7::text IS NULL OR (u.username,u.id)>($7,$8)) ORDER BY u.username,u.id LIMIT $9")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(can_manage).bind(pattern).bind(query.role_id.map(|id| id.as_uuid())).bind(query.timed_out).bind(query.after.as_ref().map(|v|v.0.as_str())).bind(query.after.as_ref().map(|v|v.1)).bind((query.limit + 1) as i64).fetch_all(&mut *tx).await.map_err(db_error)?;
        let has_more = rows.len() > query.limit;
        let members = rows
            .iter()
            .take(query.limit)
            .map(|row| {
                Ok(rustchat_application::ports::CommunityMemberItem {
                    user: user_from(row, "id", "username", "created_at")?,
                    timed_out: row.try_get("timed_out").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if has_more {
            members.last().map(|item| {
                (
                    item.user.username.as_str().to_owned(),
                    item.user.id.as_uuid(),
                )
            })
        } else {
            None
        };
        tx.commit().await.map_err(db_error)?;
        Ok(rustchat_application::ports::CommunityMemberPage {
            members,
            next_cursor,
            can_manage_members: can_manage,
        })
    }

    async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM communities WHERE id = $1 AND owner_id = $2)",
        )
        .bind(community.as_uuid())
        .bind(caller.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if owner {
            return Err(AppError::CommunityOwnerCannotLeave);
        }
        let deleted =
            sqlx::query("DELETE FROM community_members WHERE community_id = $1 AND user_id = $2")
                .bind(community.as_uuid())
                .bind(caller.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM conversation_members cm USING community_channels ch WHERE ch.conversation_id = cm.conversation_id AND ch.community_id = $1 AND cm.user_id = $2")
            .bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let community_row = sqlx::query("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
            .bind(community.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let owner_id: Uuid = community_row.try_get("owner_id").map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) AND EXISTS (SELECT 1 FROM community_members WHERE community_id=$2 AND user_id=$3) AND $1 <> $3 AND $3 <> $4")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .bind(member.as_uuid())
            .bind(owner_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM conversation_members cm USING community_channels ch WHERE ch.conversation_id=cm.conversation_id AND ch.community_id=$1 AND cm.user_id=$2")
            .bind(community.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM community_members WHERE community_id=$1 AND user_id=$2")
            .bind(community.as_uuid())
            .bind(member.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let details = serde_json::json!({"removed_user_id": member.as_uuid()});
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.removed',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(details).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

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

    async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
        max_uses: Option<i32>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let id = Uuid::now_v7();
        let result = sqlx::query("INSERT INTO community_invites (id, community_id, token_hash, created_by, created_at, expires_at, max_uses) SELECT $1, c.id, $2, $3, $4, $5, $6 FROM communities c WHERE c.id = $7 AND community_has_permission($3, c.id, 32)")
            .bind(id).bind(token_digest.0.to_vec()).bind(caller.as_uuid()).bind(now).bind(expires_at).bind(max_uses).bind(community.as_uuid())
            .execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'invite.created',$4,$5)")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"invite_id":id,"expires_at":expires_at.map(|value| value.to_string()),"max_uses":max_uses})).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 32)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let result = sqlx::query("UPDATE community_invites SET revoked_at = now() WHERE community_id = $1 AND token_hash = $2 AND revoked_at IS NULL")
            .bind(community.as_uuid()).bind(token_digest.0.to_vec()).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,created_at) VALUES($1,$2,$3,'invite.revoked',now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result = sqlx::query("UPDATE community_invites SET revoked_at = now() WHERE community_id = $1 AND id = $2 AND revoked_at IS NULL AND community_has_permission($3, community_id, 32)")
            .bind(community.as_uuid()).bind(invite.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,created_at) VALUES($1,$2,$3,'invite.revoked',now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 32)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT i.id, i.community_id, i.created_by, i.created_at, i.expires_at, i.max_uses, i.use_count, i.revoked_at FROM community_invites i WHERE i.community_id = $1 AND community_has_permission($2, i.community_id, 32) ORDER BY i.created_at DESC, i.id DESC")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok(rustchat_domain::community::Invite {
                    id: rustchat_domain::identity::InviteId::from_uuid(
                        row.try_get("id").map_err(db_error)?,
                    ),
                    community_id: CommunityId::from_uuid(
                        row.try_get("community_id").map_err(db_error)?,
                    ),
                    created_by: UserId::from_uuid(row.try_get("created_by").map_err(db_error)?),
                    created_at: row.try_get("created_at").map_err(db_error)?,
                    expires_at: row.try_get("expires_at").map_err(db_error)?,
                    max_uses: row.try_get("max_uses").map_err(db_error)?,
                    use_count: row.try_get("use_count").map_err(db_error)?,
                    revoked_at: row.try_get("revoked_at").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn join(
        &self,
        caller: UserId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Community, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT i.id, i.community_id, i.expires_at, i.max_uses, i.use_count, i.revoked_at, c.owner_id, c.name, c.description, c.created_at FROM community_invites i JOIN communities c ON c.id = i.community_id WHERE i.token_hash = $1 FOR UPDATE OF i")
            .bind(token_digest.0.to_vec()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let community_id: Uuid = row.try_get("community_id").map_err(db_error)?;
        let controls = sqlx::query("SELECT join_limit,join_pause_seconds,joins_paused_until FROM communities WHERE id=$1 FOR UPDATE")
            .bind(community_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let banned: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_bans WHERE community_id=$1 AND user_id=$2 AND (expires_at IS NULL OR expires_at>$3))").bind(community_id).bind(caller.as_uuid()).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
        if banned {
            return Err(AppError::NotFound);
        }
        let already_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
            .bind(community_id).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !already_member {
            let expires_at: Option<OffsetDateTime> = row.try_get("expires_at").map_err(db_error)?;
            let revoked_at: Option<OffsetDateTime> = row.try_get("revoked_at").map_err(db_error)?;
            let max_uses: Option<i32> = row.try_get("max_uses").map_err(db_error)?;
            let uses: i32 = row.try_get("use_count").map_err(db_error)?;
            if revoked_at.is_some()
                || expires_at.is_some_and(|expires| expires <= now)
                || max_uses.is_some_and(|limit| uses >= limit)
            {
                return Err(AppError::NotFound);
            }
            let join_limit: i32 = controls.try_get("join_limit").map_err(db_error)?;
            if join_limit > 0 {
                let paused_until: Option<OffsetDateTime> =
                    controls.try_get("joins_paused_until").map_err(db_error)?;
                if let Some(until) = paused_until.filter(|until| *until > now) {
                    return Err(AppError::JoinPaused {
                        retry_after_secs: u64::try_from((until - now).whole_seconds().max(1))
                            .unwrap_or(1),
                    });
                }
                sqlx::query("DELETE FROM community_join_attempts WHERE community_id=$1 AND joined_at <= $2 - interval '1 minute'").bind(community_id).bind(now).execute(&mut *tx).await.map_err(db_error)?;
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM community_join_attempts WHERE community_id=$1",
                )
                .bind(community_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
                if count >= i64::from(join_limit) {
                    let pause_seconds: i32 =
                        controls.try_get("join_pause_seconds").map_err(db_error)?;
                    sqlx::query("UPDATE communities SET joins_paused_until=$2 + $3 * interval '1 second' WHERE id=$1").bind(community_id).bind(now).bind(pause_seconds).execute(&mut *tx).await.map_err(db_error)?;
                    sqlx::query("INSERT INTO community_audit_log(id,community_id,event_type,details,created_at) VALUES($1,$2,'join.paused',jsonb_build_object('join_limit',$3::int,'pause_seconds',$4::int),$5)").bind(Uuid::now_v7()).bind(community_id).bind(join_limit).bind(pause_seconds).bind(now).execute(&mut *tx).await.map_err(db_error)?;
                    tx.commit().await.map_err(db_error)?;
                    return Err(AppError::JoinPaused {
                        retry_after_secs: u64::try_from(pause_seconds).unwrap_or(60),
                    });
                }
                sqlx::query("INSERT INTO community_join_attempts(id,community_id,joined_at) VALUES($1,$2,$3)").bind(Uuid::now_v7()).bind(community_id).bind(now).execute(&mut *tx).await.map_err(db_error)?;
            }
            sqlx::query("INSERT INTO community_members (community_id, user_id, joined_at) VALUES ($1, $2, $3)")
                .bind(community_id).bind(caller.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
            let default_role: Uuid = sqlx::query_scalar(
                "SELECT id FROM community_roles WHERE community_id = $1 AND is_default",
            )
            .bind(community_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            sqlx::query("INSERT INTO community_member_roles (community_id, user_id, role_id) VALUES ($1, $2, $3)")
                .bind(community_id).bind(caller.as_uuid()).bind(default_role).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) SELECT conversation_id, $2, $3 FROM community_channels WHERE community_id = $1 ON CONFLICT DO NOTHING")
                .bind(community_id).bind(caller.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("UPDATE community_invites SET use_count = use_count + 1 WHERE id = $1")
                .bind(row.try_get::<Uuid, _>("id").map_err(db_error)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let row = sqlx::query("SELECT c.id, c.owner_id, c.name, c.description, c.created_at, count(m.user_id)::bigint AS member_count FROM communities c JOIN community_members access ON access.community_id = c.id AND access.user_id = $2 JOIN community_members m ON m.community_id = c.id WHERE c.id = $1 GROUP BY c.id")
            .bind(community_id).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        community_from(&row)
    }

    async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 4)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let position: i32 = sqlx::query_scalar("SELECT COALESCE(max(position) + 1, 0) FROM community_categories WHERE community_id = $1")
            .bind(community.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO community_categories (id, community_id, name, position) VALUES ($1, $2, $3, $4)")
            .bind(id).bind(community.as_uuid()).bind(name).bind(position).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Category {
            id: CategoryId::from_uuid(id),
            community_id: community,
            name: name.to_owned(),
            position,
        })
    }

    async fn list_categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT id, community_id, name, position FROM community_categories WHERE community_id = $1 ORDER BY position, id")
            .bind(community.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(category_from).collect()
    }

    async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT community_id FROM community_categories WHERE id = $1 AND community_has_permission($2, community_id, 4) FOR UPDATE")
            .bind(category.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let community: Uuid = row.try_get("community_id").map_err(db_error)?;
        let rows = sqlx::query("SELECT id FROM community_categories WHERE community_id = $1 ORDER BY position, id FOR UPDATE")
            .bind(community).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut ids: Vec<Uuid> = rows
            .iter()
            .map(|row| row.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        let old = ids
            .iter()
            .position(|id| *id == category.as_uuid())
            .ok_or(AppError::NotFound)?;
        let moving = ids.remove(old);
        let index = usize::try_from(position)
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(index, moving);
        let offset = i32::try_from(ids.len() + 1).map_err(AppError::internal)?;
        sqlx::query(
            "UPDATE community_categories SET position = position + $2 WHERE community_id = $1",
        )
        .bind(community)
        .bind(offset)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        for (position, id) in ids.iter().enumerate() {
            sqlx::query("UPDATE community_categories SET position = $2 WHERE id = $1")
                .bind(id)
                .bind(i32::try_from(position).map_err(AppError::internal)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        sqlx::query("UPDATE community_categories SET name = $2 WHERE id = $1")
            .bind(category.as_uuid())
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let row = sqlx::query(
            "SELECT id, community_id, name, position FROM community_categories WHERE id = $1",
        )
        .bind(category.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        category_from(&row)
    }

    async fn delete_category(&self, caller: UserId, category: CategoryId) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM community_categories WHERE id = $1 AND community_has_permission($2, community_id, 4)")
            .bind(category.as_uuid()).bind(caller.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
        now: OffsetDateTime,
    ) -> Result<Channel, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 4)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        if let Some(category) = category {
            let belongs: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_categories WHERE id = $1 AND community_id = $2)")
                .bind(category.as_uuid()).bind(community.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !belongs {
                return Err(AppError::NotFound);
            }
        }
        let position: i32 = sqlx::query_scalar(
            "SELECT COALESCE(max(position) + 1, 0) FROM community_channels WHERE community_id = $1",
        )
        .bind(community.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let conversation = Uuid::now_v7();
        sqlx::query("INSERT INTO conversations (id, kind, created_by, created_at) VALUES ($1, 'group', $2, $3)")
            .bind(conversation).bind(caller.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) SELECT $1, user_id, $2 FROM community_members WHERE community_id = $3")
            .bind(conversation).bind(now).bind(community.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO community_channels (id, community_id, conversation_id, name, description, position, read_only, created_at, category_id, channel_type) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)")
            .bind(id).bind(community.as_uuid()).bind(conversation).bind(name).bind(description).bind(position).bind(read_only).bind(now).bind(category.map(|id| id.as_uuid())).bind(channel_type.as_str())
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Channel {
            id: ChannelId::from_uuid(id),
            community_id: community,
            conversation_id: ConversationId::from_uuid(conversation),
            category_id: category,
            channel_type,
            name: name.to_owned(),
            description: description.to_owned(),
            position,
            read_only,
            created_at: now,
        })
    }

    async fn list_channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError> {
        let rows = sqlx::query("SELECT ch.id, ch.community_id, ch.conversation_id, ch.name, ch.description, ch.position, ch.read_only, ch.created_at, ch.category_id, ch.channel_type FROM community_channels ch WHERE ch.community_id = $1 AND channel_has_permission($2, ch.id, 129) ORDER BY COALESCE(ch.category_id, '00000000-0000-0000-0000-000000000000'::uuid), ch.position, ch.id")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        if rows.is_empty() {
            let is_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
                .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
            if !is_member {
                return Err(AppError::NotFound);
            }
        }
        rows.iter().map(channel_from).collect()
    }

    async fn can_join_voice(&self, caller: UserId, channel: ChannelId) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.id = $1 AND ch.channel_type = 'voice' AND channel_has_permission($2, ch.id, 513))")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)
    }

    #[allow(clippy::too_many_arguments)]
    async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        requested_position: i32,
    ) -> Result<Channel, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT community_id FROM community_channels WHERE id = $1 AND community_has_permission($2, community_id, 4) FOR UPDATE")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let community: Uuid = row.try_get("community_id").map_err(db_error)?;
        if let Some(Some(category)) = category {
            let belongs: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_categories WHERE id = $1 AND community_id = $2)")
                .bind(category.as_uuid()).bind(community).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !belongs {
                return Err(AppError::NotFound);
            }
        }
        let rows = sqlx::query("SELECT id FROM community_channels WHERE community_id = $1 ORDER BY position, id FOR UPDATE")
            .bind(community).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut ids: Vec<Uuid> = rows
            .iter()
            .map(|r| r.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        let old_index = ids
            .iter()
            .position(|id| *id == channel.as_uuid())
            .ok_or(AppError::NotFound)?;
        let id = ids.remove(old_index);
        let new_index = usize::try_from(requested_position)
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(new_index, id);
        sqlx::query(
            "UPDATE community_channels SET position = position + $2 WHERE community_id = $1",
        )
        .bind(community)
        .bind(i32::try_from(ids.len() + 1).map_err(AppError::internal)?)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        for (position, channel_id) in ids.iter().enumerate() {
            sqlx::query("UPDATE community_channels SET position = $2 WHERE id = $1")
                .bind(channel_id)
                .bind(i32::try_from(position).map_err(AppError::internal)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let updated = sqlx::query("UPDATE community_channels SET name = $2, description = $3, read_only = $4, category_id = CASE WHEN $6 THEN $5 ELSE category_id END WHERE id = $1 RETURNING id, community_id, conversation_id, name, description, position, read_only, created_at, category_id, channel_type")
            .bind(channel.as_uuid()).bind(name).bind(description).bind(read_only).bind(category.flatten().map(|id| id.as_uuid())).bind(category.is_some()).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        channel_from(&updated)
    }

    async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM conversations WHERE id = (SELECT ch.conversation_id FROM community_channels ch WHERE ch.id = $1 AND community_has_permission($2, ch.community_id, 4))")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn create_role(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        permissions: u64,
    ) -> Result<Role, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 8) AND (($3::bigint & ~community_permissions($1, $2)) = 0)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(permissions as i64).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let position: i32 = sqlx::query_scalar(
            "SELECT COALESCE(max(position) + 1, 1) FROM community_roles WHERE community_id = $1",
        )
        .bind(community.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO community_roles (id, community_id, name, position, permissions) VALUES ($1, $2, $3, $4, $5)")
            .bind(id).bind(community.as_uuid()).bind(name).bind(position).bind(permissions as i64).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Role {
            id: RoleId::from_uuid(id),
            community_id: community,
            name: name.to_owned(),
            position,
            permissions,
            is_default: false,
        })
    }

    async fn list_roles(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Role>, AppError> {
        let is_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !is_member {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT id, community_id, name, position, permissions, is_default FROM community_roles WHERE community_id = $1 ORDER BY position, id")
            .bind(community.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(role_from).collect()
    }

    async fn update_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
        name: &str,
        permissions: u64,
        requested_position: i32,
    ) -> Result<Role, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,8) AND EXISTS (SELECT 1 FROM community_roles target WHERE target.id=$3 AND target.community_id=$2 AND NOT target.is_default AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR target.position > COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default), 0)) AND (($4::bigint & ~community_permissions($1,$2)) = 0) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR $5 > COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default), 0)))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(role.as_uuid()).bind(permissions as i64).bind(requested_position).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let row = sqlx::query("SELECT id FROM community_roles WHERE community_id=$1 AND NOT is_default ORDER BY position,id FOR UPDATE")
            .bind(community.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut ids: Vec<Uuid> = row
            .iter()
            .map(|r| r.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        let old = ids
            .iter()
            .position(|id| *id == role.as_uuid())
            .ok_or(AppError::NotFound)?;
        ids.remove(old);
        let position = usize::try_from(requested_position - 1)
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(position, role.as_uuid());
        sqlx::query("UPDATE community_roles SET position = position + $2 WHERE community_id=$1 AND NOT is_default")
            .bind(community.as_uuid()).bind(i32::try_from(ids.len() + 1).map_err(AppError::internal)?)
            .execute(&mut *tx).await.map_err(db_error)?;
        for (index, role_id) in ids.iter().enumerate() {
            sqlx::query("UPDATE community_roles SET position=$2 WHERE id=$1")
                .bind(role_id)
                .bind(i32::try_from(index + 1).map_err(AppError::internal)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let updated = sqlx::query("UPDATE community_roles SET name=$3,permissions=$4 WHERE community_id=$1 AND id=$2 RETURNING id,community_id,name,position,permissions,is_default")
            .bind(community.as_uuid()).bind(role.as_uuid()).bind(name).bind(permissions as i64).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        role_from(&updated)
    }

    async fn delete_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
    ) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM community_roles r WHERE r.id=$3 AND r.community_id=$2 AND NOT r.is_default AND community_has_permission($1,$2,8) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR r.position > COALESCE((SELECT min(own.position) FROM community_member_roles mr JOIN community_roles own ON own.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT own.is_default),0))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(role.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn assign_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 16) AND EXISTS (SELECT 1 FROM community_members m JOIN community_roles r ON r.community_id = m.community_id WHERE m.community_id = $2 AND m.user_id = $3 AND r.id = $4) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id = $2 AND c.owner_id = $1) OR (SELECT r.position FROM community_roles r WHERE r.id = $4 AND r.community_id = $2) > COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id = mr.role_id WHERE mr.community_id = $2 AND mr.user_id = $1 AND NOT r.is_default), 0))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(role.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_member_roles (community_id, user_id, role_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(community.as_uuid()).bind(member.as_uuid()).bind(role.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        Ok(())
    }

    async fn remove_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM community_member_roles mr USING community_roles target WHERE mr.community_id=$2 AND mr.user_id=$3 AND mr.role_id=$4 AND target.id=mr.role_id AND NOT target.is_default AND community_has_permission($1,$2,16) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR target.position > COALESCE((SELECT min(own.position) FROM community_member_roles own_mr JOIN community_roles own ON own.id=own_mr.role_id WHERE own_mr.community_id=$2 AND own_mr.user_id=$1 AND NOT own.is_default),0))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(role.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn member_role_ids(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<Vec<Uuid>, AppError> {
        sqlx::query_scalar("SELECT ARRAY(SELECT mr.role_id FROM community_member_roles mr WHERE mr.community_id=$2 AND mr.user_id=$3 ORDER BY mr.role_id) FROM community_members m WHERE m.community_id=$2 AND m.user_id=$3 AND community_has_permission($1,$2,16)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)
    }

    async fn channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
    ) -> Result<(u64, u64, i64), AppError> {
        let row = sqlx::query("SELECT COALESCE(o.allow_permissions,0)::bigint AS allow, COALESCE(o.deny_permissions,0)::bigint AS deny, COALESCE(o.revision,0)::bigint AS revision FROM community_channels c JOIN community_roles r ON r.id=$3 AND r.community_id=c.community_id LEFT JOIN channel_role_overrides o ON o.channel_id=c.id AND o.role_id=r.id WHERE c.id=$2 AND community_has_permission($1,c.community_id,4)")
            .bind(caller.as_uuid()).bind(channel.as_uuid()).bind(role.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let allow: i64 = row.try_get("allow").map_err(db_error)?;
        let deny: i64 = row.try_get("deny").map_err(db_error)?;
        Ok((
            allow as u64,
            deny as u64,
            row.try_get("revision").map_err(db_error)?,
        ))
    }

    async fn set_channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
        allow: u64,
        deny: u64,
        expected_revision: Option<i64>,
    ) -> Result<CommunityId, AppError> {
        let community_id: Uuid = sqlx::query_scalar("SELECT c.community_id FROM community_channels c JOIN community_roles r ON r.id = $3 AND r.community_id = c.community_id WHERE c.id = $2 AND community_has_permission($1, c.community_id, 4) AND ((($4::bigint | $5::bigint) & ~community_permissions($1, c.community_id)) = 0)")
            .bind(caller.as_uuid()).bind(channel.as_uuid()).bind(role.as_uuid()).bind(allow as i64).bind(deny as i64).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let result = sqlx::query("INSERT INTO channel_role_overrides (channel_id, role_id, allow_permissions, deny_permissions, revision) SELECT $1, $2, $3, $4, 1 WHERE $5::bigint IS NULL OR $5=0 OR EXISTS (SELECT 1 FROM channel_role_overrides WHERE channel_id=$1 AND role_id=$2) ON CONFLICT (channel_id, role_id) DO UPDATE SET allow_permissions = EXCLUDED.allow_permissions, deny_permissions = EXCLUDED.deny_permissions, revision = channel_role_overrides.revision + 1 WHERE $5::bigint IS NULL OR channel_role_overrides.revision=$5")
            .bind(channel.as_uuid()).bind(role.as_uuid()).bind(allow as i64).bind(deny as i64).bind(expected_revision).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::ChannelOverrideConflict);
        }
        Ok(CommunityId::from_uuid(community_id))
    }
}

fn message_from_row(row: &PgRow) -> Result<Message, AppError> {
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

async fn resolve_mentions(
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

async fn insert_mentions(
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

async fn authorize_draft(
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

#[derive(Clone)]
pub struct PgAttachmentRepository {
    pool: PgPool,
}

impl PgAttachmentRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn attachment_from_row(row: &PgRow) -> Result<Attachment, AppError> {
    Ok(Attachment {
        id: AttachmentId::from_uuid(row.try_get("id").map_err(db_error)?),
        conversation_id: ConversationId::from_uuid(
            row.try_get("conversation_id").map_err(db_error)?,
        ),
        owner_id: UserId::from_uuid(row.try_get("owner_id").map_err(db_error)?),
        message_id: row
            .try_get::<Option<Uuid>, _>("message_id")
            .map_err(db_error)?
            .map(MessageId::from_uuid),
        file_name: row.try_get("file_name").map_err(db_error)?,
        media_type: row.try_get("media_type").map_err(db_error)?,
        byte_size: row.try_get("byte_size").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
    })
}

const ATTACHMENT_COLUMNS: &str =
    "id, conversation_id, owner_id, message_id, file_name, media_type, byte_size, created_at";

#[async_trait]
impl AttachmentRepository for PgAttachmentRepository {
    async fn reserve(
        &self,
        caller: UserId,
        conversation: ConversationId,
        id: AttachmentId,
        storage_key: &str,
        file_name: &str,
        declared_type: &str,
        byte_size: i64,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
        quota_bytes: i64,
        draft: Option<DraftSlot>,
    ) -> Result<(String, String), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: Option<Uuid> = sqlx::query_scalar("SELECT c.id FROM conversations c JOIN conversation_members cm ON cm.conversation_id = c.id AND cm.user_id = $2 WHERE c.id = $1 AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = c.id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65))) FOR UPDATE OF c")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        if allowed.is_none() {
            return Err(AppError::NotFound);
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(caller.as_uuid().to_string())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let used: i64 = sqlx::query_scalar("SELECT COALESCE(sum(byte_size), 0)::bigint FROM message_attachments WHERE owner_id = $1 AND (state = 'ready' OR (state = 'pending' AND expires_at > $2))")
            .bind(caller.as_uuid()).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
        if used.saturating_add(byte_size) > quota_bytes {
            return Err(AppError::AttachmentLimitExceeded);
        }
        let thread_root = draft.and_then(|slot| slot.thread_root);
        if draft.is_some() {
            authorize_draft(&mut tx, caller, conversation, thread_root).await?;
            let unsent: i64 = sqlx::query_scalar("SELECT count(*) FROM message_attachments WHERE owner_id = $1 AND conversation_id = $2 AND message_id IS NULL AND draft AND thread_root_id IS NOT DISTINCT FROM $3 AND state IN ('pending','ready') AND expires_at > $4")
                .bind(caller.as_uuid()).bind(conversation.as_uuid()).bind(thread_root.map(|root| root.as_uuid())).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
            if unsent >= 10 {
                return Err(AppError::AttachmentLimitExceeded);
            }
        }
        let upload_key = format!("staging/{}/{}", caller.as_uuid(), id.as_uuid());
        sqlx::query("INSERT INTO message_attachments (id, conversation_id, owner_id, storage_key, upload_key, file_name, media_type, byte_size, state, created_at, expires_at, draft, thread_root_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'pending', $9, $10, $11, $12)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(storage_key).bind(&upload_key).bind(file_name).bind(declared_type).bind(byte_size).bind(now).bind(expires_at).bind(draft.is_some()).bind(thread_root.map(|root| root.as_uuid()))
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok((upload_key, storage_key.to_owned()))
    }

    async fn pending_upload(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String, i64), AppError> {
        let row = sqlx::query("SELECT a.upload_key, a.storage_key, a.byte_size FROM message_attachments a JOIN conversation_members cm ON cm.conversation_id = a.conversation_id AND cm.user_id = $2 WHERE a.id = $1 AND a.owner_id = $2 AND a.state = 'pending' AND a.expires_at > now() AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65)))")
            .bind(attachment.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok((
            row.try_get("upload_key").map_err(db_error)?,
            row.try_get("storage_key").map_err(db_error)?,
            row.try_get("byte_size").map_err(db_error)?,
        ))
    }

    async fn complete(
        &self,
        caller: UserId,
        attachment: AttachmentId,
        media_type: &str,
        actual_size: i64,
        now: OffsetDateTime,
        keep_until: OffsetDateTime,
    ) -> Result<Attachment, AppError> {
        let query = format!(
            "UPDATE message_attachments a SET state = 'ready', media_type = $3, expires_at = $6 WHERE a.id = $1 AND a.owner_id = $2 AND a.state = 'pending' AND a.expires_at > $4 AND a.byte_size = $5 AND EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id = a.conversation_id AND cm.user_id = $2) AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND (ch.read_only OR NOT channel_has_permission($2, ch.id, 65))) RETURNING {ATTACHMENT_COLUMNS}"
        );
        let row = sqlx::query(&query)
            .bind(attachment.as_uuid())
            .bind(caller.as_uuid())
            .bind(media_type)
            .bind(now)
            .bind(actual_size)
            .bind(keep_until)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        attachment_from_row(&row)
    }

    async fn for_download(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(Attachment, String), AppError> {
        let query = "SELECT a.id, a.conversation_id, a.owner_id, a.message_id, a.file_name, a.media_type, a.byte_size, a.created_at, a.storage_key FROM message_attachments a JOIN conversation_members cm ON cm.conversation_id = a.conversation_id AND cm.user_id = $2 JOIN messages m ON m.id = a.message_id AND m.conversation_id = a.conversation_id AND m.deleted_at IS NULL WHERE a.id = $1 AND a.state = 'ready' AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND NOT channel_has_permission($2, ch.id, 129))";
        let row = sqlx::query(query)
            .bind(attachment.as_uuid())
            .bind(caller.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        Ok((
            attachment_from_row(&row)?,
            row.try_get("storage_key").map_err(db_error)?,
        ))
    }

    async fn attach_to_message(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        attachments: &[AttachmentId],
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM messages m JOIN conversation_members cm ON cm.conversation_id = m.conversation_id AND cm.user_id = $3 WHERE m.id = $2 AND m.conversation_id = $1 AND m.sender_id = $3 AND m.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = $1 AND (ch.read_only OR NOT channel_has_permission($3, ch.id, 65))))")
            .bind(conversation.as_uuid()).bind(message.as_uuid()).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let existing_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM message_attachments WHERE message_id = $1")
                .bind(message.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        if existing_count + attachments.len() as i64 > 10 {
            return Err(AppError::InvalidAttachmentRequest);
        }
        let mut unique = HashSet::new();
        for id in attachments {
            if !unique.insert(id.as_uuid()) {
                return Err(AppError::InvalidAttachmentRequest);
            }
        }
        let updated = sqlx::query("UPDATE message_attachments a SET message_id = $1, position = linked.ordinality::smallint FROM unnest($2::uuid[]) WITH ORDINALITY AS linked(id, ordinality) WHERE a.id = linked.id AND a.conversation_id = $3 AND a.owner_id = $4 AND a.state = 'ready' AND a.message_id IS NULL AND a.expires_at > now()")
            .bind(message.as_uuid()).bind(attachments.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>()).bind(conversation.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        if updated.rows_affected() != attachments.len() as u64 {
            return Err(AppError::NotFound);
        }
        tx.commit().await.map_err(db_error)
    }

    async fn list_for_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<Attachment>, AppError> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query("SELECT a.id, a.conversation_id, a.owner_id, a.message_id, a.file_name, a.media_type, a.byte_size, a.created_at FROM message_attachments a JOIN conversation_members cm ON cm.conversation_id = a.conversation_id AND cm.user_id = $2 JOIN messages m ON m.id = a.message_id AND m.deleted_at IS NULL WHERE a.conversation_id = $1 AND a.message_id = ANY($3) AND a.state = 'ready' AND NOT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id = a.conversation_id AND NOT channel_has_permission($2, ch.id, 129)) ORDER BY a.message_id, a.position")
            .bind(conversation.as_uuid()).bind(caller.as_uuid()).bind(messages.iter().map(MessageId::as_uuid).collect::<Vec<_>>()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(attachment_from_row).collect()
    }

    async fn draft_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        slot: DraftSlot,
        now: OffsetDateTime,
    ) -> Result<Vec<Attachment>, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        authorize_draft(&mut tx, caller, conversation, slot.thread_root).await?;
        let query = format!(
            "SELECT {ATTACHMENT_COLUMNS} FROM message_attachments WHERE owner_id = $1 AND conversation_id = $2 AND message_id IS NULL AND draft AND thread_root_id IS NOT DISTINCT FROM $3 AND state = 'ready' AND expires_at > $4 ORDER BY created_at, id LIMIT 10"
        );
        let rows = sqlx::query(&query)
            .bind(caller.as_uuid())
            .bind(conversation.as_uuid())
            .bind(slot.thread_root.map(|root| root.as_uuid()))
            .bind(now)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        rows.iter().map(attachment_from_row).collect()
    }

    async fn delete_unattached(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String), AppError> {
        let row = sqlx::query("DELETE FROM message_attachments WHERE id = $1 AND owner_id = $2 AND message_id IS NULL RETURNING upload_key, storage_key")
            .bind(attachment.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok((
            row.try_get("upload_key").map_err(db_error)?,
            row.try_get("storage_key").map_err(db_error)?,
        ))
    }

    async fn claim_expired_pending_uploads(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<rustchat_application::ports::ExpiredAttachmentUpload>, AppError> {
        let limit = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        // Claiming also expires the row, so a failed object delete is retried and
        // the file can never be sent in the meantime.
        let rows = sqlx::query("WITH candidates AS (SELECT u.id FROM message_attachments u WHERE u.message_id IS NULL AND ((u.state='pending' AND u.expires_at <= $1) OR (u.state='ready' AND (u.expires_at <= $1 OR NOT EXISTS (SELECT 1 FROM conversation_members cm WHERE cm.conversation_id=u.conversation_id AND cm.user_id=u.owner_id) OR EXISTS (SELECT 1 FROM community_channels ch WHERE ch.conversation_id=u.conversation_id AND NOT channel_has_permission(u.owner_id,ch.id,1))))) ORDER BY u.expires_at,u.id FOR UPDATE OF u SKIP LOCKED LIMIT $2) UPDATE message_attachments a SET state='deleting', expires_at=LEAST(a.expires_at,$1) FROM candidates c WHERE a.id=c.id RETURNING a.id,a.upload_key,a.storage_key")
            .bind(now)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        rows.iter()
            .map(|row| {
                Ok(rustchat_application::ports::ExpiredAttachmentUpload {
                    id: AttachmentId::from_uuid(row.try_get("id").map_err(db_error)?),
                    upload_key: row.try_get("upload_key").map_err(db_error)?,
                    storage_key: row.try_get("storage_key").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn release_expired_pending_uploads(&self, ids: &[AttachmentId]) -> Result<(), AppError> {
        if ids.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE message_attachments SET state='pending' WHERE id=ANY($1) AND state='deleting'",
        )
        .bind(ids.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }

    async fn purge_expired_pending_uploads(
        &self,
        ids: &[AttachmentId],
        now: OffsetDateTime,
    ) -> Result<u64, AppError> {
        if ids.is_empty() {
            return Ok(0);
        }
        sqlx::query("DELETE FROM message_attachments WHERE id = ANY($1) AND state = 'deleting' AND expires_at <= $2")
            .bind(ids.iter().map(AttachmentId::as_uuid).collect::<Vec<_>>())
            .bind(now)
            .execute(&self.pool)
            .await
            .map(|result| result.rows_affected())
            .map_err(db_error)
    }
}

#[derive(Clone)]
pub struct PgOutboxRepository {
    pool: PgPool,
}

impl PgOutboxRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl rustchat_application::ports::OutboxRepository for PgOutboxRepository {
    async fn message_by_id(&self, message_id: MessageId) -> Result<Option<Message>, AppError> {
        let row = sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM messages m WHERE m.id = $1")
            .bind(message_id.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?;
        row.as_ref().map(message_from_row).transpose()
    }

    async fn pending_messages(&self, limit: usize) -> Result<Vec<Message>, AppError> {
        let limit = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        // Claim first, then read: SKIP LOCKED gives concurrent instances disjoint events,
        // and the lease lets another instance take over if this one dies mid-dispatch.
        let claimed: Vec<Uuid> = sqlx::query_scalar(
            "UPDATE outbox_events SET claimed_until = now() + interval '30 seconds' \
             WHERE id IN (SELECT id FROM outbox_events \
                          WHERE published_at IS NULL AND (claimed_until IS NULL OR claimed_until <= now()) \
                          ORDER BY created_at, id LIMIT $1 FOR UPDATE SKIP LOCKED) \
             RETURNING id",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        if claimed.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query("SELECT m.id, m.conversation_id, m.sender_id, m.webhook_name, m.sequence, m.client_message_id, m.reply_to_message_id, m.thread_root_id, m.also_in_channel, m.thread_reply_count, m.thread_last_reply_at, m.content, m.created_at, m.edited_at, m.deleted_at, ARRAY(SELECT mm.user_id FROM message_mentions mm WHERE mm.message_id = m.id ORDER BY mm.user_id) AS mentioned_user_ids FROM outbox_events o JOIN messages m ON m.id = COALESCE(NULLIF(o.payload->>'message_id', '')::uuid, NULLIF(o.payload->'payload'->>'message_id', '')::uuid, o.id) WHERE o.id = ANY($1) ORDER BY o.created_at, o.id")
            .bind(&claimed).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(message_from_row).collect()
    }

    async fn mark_message_published(&self, message_id: MessageId) -> Result<(), AppError> {
        sqlx::query("UPDATE outbox_events SET published_at = $2 WHERE published_at IS NULL AND (id = $1 OR payload->>'message_id' = $1::text OR payload->'payload'->>'message_id' = $1::text)")
        .bind(message_id.as_uuid())
        .bind(OffsetDateTime::now_utc())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration as TimeDuration;

    fn now() -> OffsetDateTime {
        // Truncate to microseconds, the precision PostgreSQL stores.
        let t = OffsetDateTime::now_utc();
        t.replace_nanosecond((t.nanosecond() / 1000) * 1000)
            .unwrap()
    }

    async fn add_user(users: &PgUserRepository, name: &str) -> NewUser {
        let user = NewUser {
            id: UserId::new(),
            username: Username::parse(name).unwrap(),
            email: None,
            password_hash: "$argon2id$placeholder".into(),
            created_at: now(),
        };
        let outcome = users
            .create(NewUser {
                id: user.id,
                username: user.username.clone(),
                email: user.email.clone(),
                password_hash: user.password_hash.clone(),
                created_at: user.created_at,
            })
            .await
            .unwrap();
        assert_eq!(outcome, CreateUserOutcome::Created);
        user
    }

    fn new_session(user_id: UserId, byte: u8, ttl: TimeDuration) -> NewSession {
        let created_at = now();
        NewSession {
            session: Session {
                id: SessionId::new(),
                user_id,
                created_at,
                expires_at: created_at + ttl,
            },
            token_digest: TokenDigest([byte; 32]),
        }
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn create_and_find_user(pool: PgPool) {
        let users = PgUserRepository::new(pool);
        let created = add_user(&users, "alice").await;
        let found = users
            .find_credentials(&Username::parse("ALICE").unwrap())
            .await
            .unwrap()
            .expect("user should exist");
        assert_eq!(found.user.id, created.id);
        assert_eq!(found.password_hash, created.password_hash);
        assert!(
            users
                .find_credentials(&Username::parse("nobody").unwrap())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn duplicate_username_is_rejected_by_the_database(pool: PgPool) {
        let users = PgUserRepository::new(pool);
        add_user(&users, "alice").await;
        let outcome = users
            .create(NewUser {
                id: UserId::new(),
                username: Username::parse("Alice").unwrap(),
                email: None,
                password_hash: "x".into(),
                created_at: now(),
            })
            .await
            .unwrap();
        assert_eq!(outcome, CreateUserOutcome::UsernameTaken);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn schema_rejects_unnormalized_usernames(pool: PgPool) {
        let result = sqlx::query(
            "INSERT INTO users (id, username, password_hash, created_at) \
             VALUES ($1, 'Mixed_Case', 'x', now())",
        )
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await;
        assert!(result.is_err(), "CHECK constraint must reject upper case");
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn session_lifecycle(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let sessions = PgSessionRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        let new = new_session(alice.id, 7, TimeDuration::hours(1));
        let (id, digest) = (new.session.id, new.token_digest);
        sessions.insert(new).await.unwrap();

        let found = sessions
            .find_active(&digest, now())
            .await
            .unwrap()
            .expect("active session");
        assert_eq!(found.session.id, id);
        assert_eq!(found.user.id, alice.id);
        assert_eq!(found.user.username.as_str(), "alice");

        assert!(sessions.revoke(alice.id, id, now()).await.unwrap());
        assert!(
            sessions
                .find_active(&digest, now())
                .await
                .unwrap()
                .is_none()
        );
        assert!(!sessions.revoke(alice.id, id, now()).await.unwrap());
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn expired_sessions_are_not_active(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let sessions = PgSessionRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        let new = new_session(alice.id, 9, TimeDuration::hours(1));
        let (digest, expires_at) = (new.token_digest, new.session.expires_at);
        sessions.insert(new).await.unwrap();

        assert!(
            sessions
                .find_active(&digest, expires_at - TimeDuration::seconds(1))
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            sessions
                .find_active(&digest, expires_at)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            sessions
                .list_active(alice.id, expires_at)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn revoke_is_scoped_to_the_owner(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let sessions = PgSessionRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        let bobby = add_user(&users, "bobby").await;
        let new = new_session(alice.id, 3, TimeDuration::hours(1));
        let (id, digest) = (new.session.id, new.token_digest);
        sessions.insert(new).await.unwrap();

        assert!(!sessions.revoke(bobby.id, id, now()).await.unwrap());
        assert!(
            sessions
                .find_active(&digest, now())
                .await
                .unwrap()
                .is_some()
        );
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn list_active_only_returns_own_live_sessions(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let sessions = PgSessionRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        let bobby = add_user(&users, "bobby").await;
        let revoked = new_session(alice.id, 1, TimeDuration::hours(1));
        let revoked_id = revoked.session.id;
        sessions.insert(revoked).await.unwrap();
        sessions
            .insert(new_session(alice.id, 2, TimeDuration::hours(1)))
            .await
            .unwrap();
        sessions
            .insert(new_session(bobby.id, 4, TimeDuration::hours(1)))
            .await
            .unwrap();
        sessions.revoke(alice.id, revoked_id, now()).await.unwrap();

        let listed = sessions.list_active(alice.id, now()).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].user_id, alice.id);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn duplicate_token_digest_is_rejected(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let sessions = PgSessionRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        sessions
            .insert(new_session(alice.id, 5, TimeDuration::hours(1)))
            .await
            .unwrap();
        let again = sessions
            .insert(new_session(alice.id, 5, TimeDuration::hours(1)))
            .await;
        assert!(again.is_err());
    }

    fn sealed(byte: u8) -> EncryptedSecret {
        EncryptedSecret {
            ciphertext: vec![byte; 36],
            nonce: [byte; 12],
        }
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn totp_enrolment_confirms_once_and_never_replaces_a_confirmed_secret(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let mfa = PgMfaRepository::new(pool);
        let alice = add_user(&users, "alice").await;

        assert!(mfa.totp(alice.id).await.unwrap().is_none());
        assert!(mfa.begin_totp(alice.id, &sealed(1), now()).await.unwrap());
        // A pending secret can be restarted.
        assert!(mfa.begin_totp(alice.id, &sealed(2), now()).await.unwrap());
        let pending = mfa.totp(alice.id).await.unwrap().unwrap();
        assert_eq!(pending.secret, sealed(2));
        assert!(!pending.confirmed);
        // An unconfirmed secret cannot be used for a step.
        assert!(!mfa.use_totp_step(alice.id, 10).await.unwrap());

        let digests = [TokenDigest([1; 32]), TokenDigest([2; 32])];
        assert!(
            mfa.confirm_totp(alice.id, 10, &digests, now())
                .await
                .unwrap()
        );
        assert!(
            !mfa.confirm_totp(alice.id, 11, &digests, now())
                .await
                .unwrap()
        );
        assert!(!mfa.begin_totp(alice.id, &sealed(3), now()).await.unwrap());
        let confirmed = mfa.totp(alice.id).await.unwrap().unwrap();
        assert!(confirmed.confirmed);
        assert_eq!(
            confirmed.secret,
            sealed(2),
            "the confirmed secret is untouched"
        );
        assert_eq!(confirmed.last_used_step, Some(10));
        assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 2);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn a_totp_step_and_a_recovery_code_are_accepted_once(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let mfa = PgMfaRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        let bobby = add_user(&users, "bobby").await;
        mfa.begin_totp(alice.id, &sealed(1), now()).await.unwrap();
        mfa.confirm_totp(alice.id, 10, &[TokenDigest([9; 32])], now())
            .await
            .unwrap();

        for (step, accepted) in [(10, false), (9, false), (11, true), (11, false), (12, true)] {
            assert_eq!(
                mfa.use_totp_step(alice.id, step).await.unwrap(),
                accepted,
                "step {step}"
            );
        }
        assert!(
            !mfa.use_totp_step(bobby.id, 50).await.unwrap(),
            "no secret, no step"
        );

        assert!(
            !mfa.use_recovery_code(bobby.id, &TokenDigest([9; 32]), now())
                .await
                .unwrap()
        );
        assert!(
            mfa.use_recovery_code(alice.id, &TokenDigest([9; 32]), now())
                .await
                .unwrap()
        );
        assert!(
            !mfa.use_recovery_code(alice.id, &TokenDigest([9; 32]), now())
                .await
                .unwrap()
        );
        assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 0);

        mfa.replace_recovery_codes(alice.id, &[TokenDigest([5; 32])], now())
            .await
            .unwrap();
        assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 1);
        mfa.disable_totp(alice.id).await.unwrap();
        assert!(mfa.totp(alice.id).await.unwrap().is_none());
        assert_eq!(mfa.recovery_codes_remaining(alice.id).await.unwrap(), 0);
    }

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn challenges_allow_limited_attempts_expire_and_need_an_active_user(pool: PgPool) {
        let users = PgUserRepository::new(pool.clone());
        let mfa = PgMfaRepository::new(pool);
        let alice = add_user(&users, "alice").await;
        let digest = TokenDigest([3; 32]);
        let start = now();
        mfa.create_challenge(alice.id, digest, start, start + TimeDuration::minutes(5))
            .await
            .unwrap();

        for attempt in 1..=3 {
            let user = mfa.attempt_challenge(&digest, start, 3).await.unwrap();
            assert_eq!(
                user.map(|u| u.username.as_str().to_owned()).as_deref(),
                Some("alice"),
                "attempt {attempt}"
            );
        }
        assert!(
            mfa.attempt_challenge(&digest, start, 3)
                .await
                .unwrap()
                .is_none(),
            "attempts spent"
        );

        let fresh = TokenDigest([4; 32]);
        mfa.create_challenge(alice.id, fresh, start, start + TimeDuration::minutes(5))
            .await
            .unwrap();
        assert!(
            mfa.attempt_challenge(&fresh, start + TimeDuration::minutes(5), 3)
                .await
                .unwrap()
                .is_none(),
            "expired"
        );
        assert!(
            mfa.attempt_challenge(&TokenDigest([8; 32]), start, 3)
                .await
                .unwrap()
                .is_none()
        );

        // A suspended user's challenge no longer works.
        let user_repo = PgUserRepository::new(mfa.pool.clone());
        sqlx::query("UPDATE users SET suspended_at = now() WHERE id = $1")
            .bind(alice.id.as_uuid())
            .execute(&user_repo.pool)
            .await
            .unwrap();
        mfa.create_challenge(
            alice.id,
            TokenDigest([5; 32]),
            start,
            start + TimeDuration::minutes(5),
        )
        .await
        .unwrap();
        assert!(
            mfa.attempt_challenge(&TokenDigest([5; 32]), start, 3)
                .await
                .unwrap()
                .is_none()
        );

        mfa.delete_challenge(&TokenDigest([5; 32])).await.unwrap();
    }
}
