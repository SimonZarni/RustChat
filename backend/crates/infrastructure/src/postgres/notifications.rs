//! Notification storage.

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{
        CommunityNotificationPreferences, ConversationNotificationPreferences, DndSchedule,
        NotificationRecord, NotificationRepository, WebPushSubscription,
    },
};
use rustchat_domain::identity::{ConversationId, UserId};
use sqlx::{PgPool, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::db_error;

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
