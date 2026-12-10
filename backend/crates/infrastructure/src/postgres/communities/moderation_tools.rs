//! Reports, moderation history and escalation, member notes, the audit log and spam settings.

use crate::moderation;
use async_trait::async_trait;
use rustchat_application::{error::AppError, ports::AuditPage};
use rustchat_domain::identity::{CommunityId, MessageId, UserId};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::{db_error, rows::audit_page};
use rustchat_application::ports::CommunityModeration;

use super::PgCommunityRepository;

#[async_trait]
impl CommunityModeration for PgCommunityRepository {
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
}
