//! Moderator notes, moderation history and the moderation member search.

use rustchat_application::{
    error::AppError,
    ports::{
        EscalationSettings, EscalationSettingsSummary, EscalationSuggestion, EscalationSuggestions,
        MemberNote, MemberNotePage, ModerationCategory, ModerationHistoryEntry,
        ModerationHistoryPage, ModerationHistoryQuery, ModerationSubject, ModerationSubjectPage,
        ModerationSubjectQuery, REPEAT_EVENT_MINIMUM, RepeatOffender, RepeatOffenderPage,
        ReportCursor,
    },
};
use rustchat_domain::identity::{CommunityId, UserId};
use sqlx::{PgPool, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;

const MAX_NOTES_PER_MEMBER: i64 = 100;

/// `subjects(id)`: members of community `$1` and everyone with a moderation record there.
macro_rules! subjects {
    () => {
        "WITH subjects(id) AS (\
         SELECT user_id FROM community_members WHERE community_id=$1 \
         UNION SELECT user_id FROM community_bans WHERE community_id=$1 \
         UNION SELECT target_user_id FROM community_reports WHERE community_id=$1 AND target_user_id IS NOT NULL \
         UNION SELECT m.sender_id FROM community_reports r JOIN messages m ON m.id=r.target_message_id WHERE r.community_id=$1 \
         UNION SELECT subject_id FROM community_member_notes WHERE community_id=$1 \
         UNION SELECT actor_id FROM community_audit_log WHERE community_id=$1 AND event_type='spam.message_blocked' \
         UNION SELECT (details->>'user_id')::uuid FROM community_audit_log WHERE community_id=$1 AND event_type IN ('member.banned','member.unbanned','member.timed_out','member.timeout_cleared') \
         UNION SELECT (details->>'removed_user_id')::uuid FROM community_audit_log WHERE community_id=$1 AND event_type='member.removed') "
    };
}

/// Manage-members (16) is required; a refusal is indistinguishable from a missing community.
async fn require_moderator<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    caller: UserId,
    community: CommunityId,
) -> Result<(), AppError> {
    let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
        .bind(caller.as_uuid())
        .bind(community.as_uuid())
        .fetch_one(executor)
        .await
        .map_err(db_error)?;
    permitted.then_some(()).ok_or(AppError::NotFound)
}

fn category_events(category: ModerationCategory) -> Vec<&'static str> {
    match category {
        ModerationCategory::Reports => vec!["report.created", "report.resolved"],
        ModerationCategory::Bans => vec!["member.banned", "member.unbanned"],
        ModerationCategory::Timeouts => vec![
            "member.timed_out",
            "member.timeout_cleared",
            "escalation.dismissed",
        ],
        ModerationCategory::Removals => vec!["member.removed"],
        ModerationCategory::Spam => vec!["spam.message_blocked"],
    }
}

pub(crate) async fn history(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    member: UserId,
    query: ModerationHistoryQuery,
) -> Result<ModerationHistoryPage, AppError> {
    require_moderator(pool, caller, community).await?;
    let events = query.category.map(category_events);
    let rows = sqlx::query("WITH history AS (\
          SELECT a.id,a.created_at,a.event_type,CASE WHEN a.event_type='spam.message_blocked' THEN jsonb_build_object('reason',a.details->>'reason','count',a.details->'count') ELSE a.details END AS details,CASE WHEN a.event_type='spam.message_blocked' THEN NULL ELSE a.actor_id END AS actor_id FROM community_audit_log a WHERE a.community_id=$1 AND community_has_permission($2,a.community_id,16) AND ((a.event_type IN ('member.banned','member.unbanned','member.timed_out','member.timeout_cleared','escalation.dismissed') AND a.details->>'user_id'=$3::uuid::text) OR (a.event_type='member.removed' AND a.details->>'removed_user_id'=$3::uuid::text) OR (a.event_type='spam.message_blocked' AND a.actor_id=$3)) \
          UNION ALL SELECT r.id,r.created_at,'report.created'::text,jsonb_build_object('report_id',r.id,'target_kind',r.target_kind,'resolved',r.resolved_at IS NOT NULL),NULL::uuid FROM community_reports r LEFT JOIN messages m ON m.id=r.target_message_id WHERE r.community_id=$1 AND community_has_permission($2,r.community_id,16) AND (r.target_user_id=$3 OR m.sender_id=$3) \
          UNION ALL SELECT a.id,a.created_at,a.event_type,jsonb_build_object('report_id',r.id,'resolution',r.resolution),a.actor_id FROM community_audit_log a JOIN community_reports r ON r.community_id=a.community_id AND a.details->>'report_id'=r.id::text LEFT JOIN messages m ON m.id=r.target_message_id WHERE a.community_id=$1 AND community_has_permission($2,a.community_id,16) AND a.event_type='report.resolved' AND (r.target_user_id=$3 OR m.sender_id=$3)) \
          SELECT h.id,h.created_at,h.event_type,h.details,u.username AS actor_username FROM history h LEFT JOIN users u ON u.id=h.actor_id \
          WHERE ($4::timestamptz IS NULL OR (h.created_at,h.id)<($4,$5)) AND ($7::text[] IS NULL OR h.event_type=ANY($7)) AND ($8::timestamptz IS NULL OR h.created_at>=$8) AND ($9::timestamptz IS NULL OR h.created_at<$9) \
          ORDER BY h.created_at DESC,h.id DESC LIMIT $6")
        .bind(community.as_uuid())
        .bind(caller.as_uuid())
        .bind(member.as_uuid())
        .bind(query.before.map(|c| c.created_at))
        .bind(query.before.map(|c| c.id))
        .bind(i64::try_from(query.limit.saturating_add(1)).unwrap_or(i64::MAX))
        .bind(events)
        .bind(query.since)
        .bind(query.until)
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
    let has_more = rows.len() > query.limit;
    let entries = rows
        .iter()
        .take(query.limit)
        .map(|r| {
            Ok(ModerationHistoryEntry {
                id: r.try_get("id").map_err(db_error)?,
                event_type: r.try_get("event_type").map_err(db_error)?,
                details: r.try_get("details").map_err(db_error)?,
                actor_username: r.try_get("actor_username").map_err(db_error)?,
                created_at: r.try_get("created_at").map_err(db_error)?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let next_cursor = entries.last().filter(|_| has_more).map(|e| ReportCursor {
        created_at: e.created_at,
        id: e.id,
    });
    Ok(ModerationHistoryPage {
        entries,
        next_cursor,
    })
}

pub(crate) async fn search_subjects(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    now: OffsetDateTime,
    query: ModerationSubjectQuery,
) -> Result<ModerationSubjectPage, AppError> {
    require_moderator(pool, caller, community).await?;
    let pattern = format!(
        "%{}%",
        rustchat_application::search::escape_like(&query.search)
    );
    let rows = sqlx::query(concat!(
        subjects!(),
        "SELECT u.id,u.username,CASE \
         WHEN EXISTS (SELECT 1 FROM community_members cm WHERE cm.community_id=$1 AND cm.user_id=u.id) THEN 'member' \
         WHEN EXISTS (SELECT 1 FROM community_bans b WHERE b.community_id=$1 AND b.user_id=u.id AND (b.expires_at IS NULL OR b.expires_at>$2)) THEN 'banned' \
         ELSE 'former' END AS status \
         FROM subjects s JOIN users u ON u.id=s.id \
         WHERE u.username ILIKE $3 AND ($4::text IS NULL OR (u.username,u.id)>($4,$5)) \
         ORDER BY u.username,u.id LIMIT $6"
    ))
    .bind(community.as_uuid())
    .bind(now)
    .bind(pattern)
    .bind(query.after.as_ref().map(|v| v.0.as_str()))
    .bind(query.after.as_ref().map(|v| v.1))
    .bind(i64::try_from(query.limit + 1).unwrap_or(101))
    .fetch_all(pool)
    .await
    .map_err(db_error)?;
    let has_more = rows.len() > query.limit;
    let members = rows
        .iter()
        .take(query.limit)
        .map(|r| {
            Ok(ModerationSubject {
                id: r.try_get("id").map_err(db_error)?,
                username: r.try_get("username").map_err(db_error)?,
                status: r.try_get("status").map_err(db_error)?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let next_cursor = members
        .last()
        .filter(|_| has_more)
        .map(|m| (m.username.clone(), m.id));
    Ok(ModerationSubjectPage {
        members,
        next_cursor,
    })
}

pub(crate) async fn repeat_offenders(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    now: OffsetDateTime,
    since: OffsetDateTime,
    before: Option<ReportCursor>,
    limit: usize,
) -> Result<RepeatOffenderPage, AppError> {
    require_moderator(pool, caller, community).await?;
    // Reversals (unban, timeout cleared) and resolutions are not offences.
    let rows = sqlx::query(
        "WITH events(subject,kind,at,attempts,reporter) AS (\
         SELECT COALESCE(r.target_user_id,m.sender_id), CASE WHEN r.resolved_at IS NULL THEN 'open' ELSE 'resolved' END, r.created_at, 0::bigint, r.reporter_id \
         FROM community_reports r LEFT JOIN messages m ON m.id=r.target_message_id WHERE r.community_id=$1 AND r.created_at>=$2 \
         UNION ALL SELECT actor_id, 'spam', created_at, COALESCE((details->>'count')::bigint,1), NULL::uuid \
         FROM community_audit_log WHERE community_id=$1 AND created_at>=$2 AND event_type='spam.message_blocked' \
         UNION ALL SELECT (details->>'user_id')::uuid, CASE event_type WHEN 'member.banned' THEN 'ban' ELSE 'timeout' END, created_at, 0::bigint, NULL::uuid \
         FROM community_audit_log WHERE community_id=$1 AND created_at>=$2 AND event_type IN ('member.banned','member.timed_out') \
         UNION ALL SELECT (details->>'removed_user_id')::uuid, 'removal', created_at, 0::bigint, NULL::uuid \
         FROM community_audit_log WHERE community_id=$1 AND created_at>=$2 AND event_type='member.removed') \
         SELECT u.id, u.username, CASE \
         WHEN EXISTS (SELECT 1 FROM community_members cm WHERE cm.community_id=$1 AND cm.user_id=u.id) THEN 'member' \
         WHEN EXISTS (SELECT 1 FROM community_bans b WHERE b.community_id=$1 AND b.user_id=u.id AND (b.expires_at IS NULL OR b.expires_at>$3)) THEN 'banned' \
         ELSE 'former' END AS status, \
         count(*) FILTER (WHERE e.kind='open') AS open_reports, \
         count(*) FILTER (WHERE e.kind='resolved') AS resolved_reports, \
         count(DISTINCT e.reporter) AS reporters, \
         COALESCE(sum(e.attempts),0)::bigint AS blocked_attempts, \
         count(*) FILTER (WHERE e.kind='timeout') AS timeouts, \
         count(*) FILTER (WHERE e.kind='ban') AS bans, \
         count(*) FILTER (WHERE e.kind='removal') AS removals, \
         max(e.at) AS last_event_at \
         FROM events e JOIN users u ON u.id=e.subject \
         WHERE u.id<>$4 AND u.deleted_at IS NULL AND community_has_permission($4,$1,16) \
         GROUP BY u.id, u.username \
         HAVING count(*)>=$5 AND ($6::timestamptz IS NULL OR (max(e.at),u.id)<($6,$7)) \
         ORDER BY max(e.at) DESC, u.id DESC LIMIT $8",
    )
    .bind(community.as_uuid())
    .bind(since)
    .bind(now)
    .bind(caller.as_uuid())
    .bind(REPEAT_EVENT_MINIMUM)
    .bind(before.map(|c| c.created_at))
    .bind(before.map(|c| c.id))
    .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
    .fetch_all(pool)
    .await
    .map_err(db_error)?;
    let has_more = rows.len() > limit;
    let members = rows
        .iter()
        .take(limit)
        .map(|r| {
            let count = |column: &str| r.try_get::<i64, _>(column).map_err(db_error);
            Ok(RepeatOffender {
                id: r.try_get("id").map_err(db_error)?,
                username: r.try_get("username").map_err(db_error)?,
                status: r.try_get("status").map_err(db_error)?,
                open_reports: count("open_reports")?,
                resolved_reports: count("resolved_reports")?,
                reporters: count("reporters")?,
                blocked_attempts: count("blocked_attempts")?,
                timeouts: count("timeouts")?,
                bans: count("bans")?,
                removals: count("removals")?,
                last_event_at: r.try_get("last_event_at").map_err(db_error)?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let next_cursor = members.last().filter(|_| has_more).map(|m| ReportCursor {
        created_at: m.last_event_at,
        id: m.id,
    });
    Ok(RepeatOffenderPage {
        members,
        next_cursor,
    })
}

/// Missing settings read as the defaults, so suggestions stay off until saved.
async fn stored_settings<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    community: CommunityId,
) -> Result<EscalationSettings, AppError> {
    let row = sqlx::query("SELECT enabled,block_threshold,window_hours,timeout_minutes FROM community_escalation_settings WHERE community_id=$1")
        .bind(community.as_uuid())
        .fetch_optional(executor)
        .await
        .map_err(db_error)?;
    let Some(row) = row else {
        return Ok(EscalationSettings::default());
    };
    Ok(EscalationSettings {
        enabled: row.try_get("enabled").map_err(db_error)?,
        block_threshold: row.try_get("block_threshold").map_err(db_error)?,
        window_hours: row.try_get("window_hours").map_err(db_error)?,
        timeout_minutes: row.try_get("timeout_minutes").map_err(db_error)?,
    })
}

/// Manage-community (2), matching the other spam settings.
async fn require_manager<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    caller: UserId,
    community: CommunityId,
) -> Result<(), AppError> {
    let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,2)")
        .bind(caller.as_uuid())
        .bind(community.as_uuid())
        .fetch_one(executor)
        .await
        .map_err(db_error)?;
    permitted.then_some(()).ok_or(AppError::NotFound)
}

pub(crate) async fn escalation_settings(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
) -> Result<EscalationSettings, AppError> {
    require_manager(pool, caller, community).await?;
    stored_settings(pool, community).await
}

pub(crate) async fn set_escalation_settings(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    settings: EscalationSettings,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    require_manager(&mut *tx, caller, community).await?;
    sqlx::query("INSERT INTO community_escalation_settings(community_id,enabled,block_threshold,window_hours,timeout_minutes) VALUES($1,$2,$3,$4,$5) ON CONFLICT(community_id) DO UPDATE SET enabled=EXCLUDED.enabled,block_threshold=EXCLUDED.block_threshold,window_hours=EXCLUDED.window_hours,timeout_minutes=EXCLUDED.timeout_minutes")
        .bind(community.as_uuid())
        .bind(settings.enabled)
        .bind(settings.block_threshold)
        .bind(settings.window_hours)
        .bind(settings.timeout_minutes)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'escalation.settings_updated',$4,now())")
        .bind(Uuid::now_v7())
        .bind(community.as_uuid())
        .bind(caller.as_uuid())
        .bind(serde_json::json!(settings))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)
}

/// Suggestions for members the caller could time out (the same hierarchy rule as
/// `set_timeout`). Blocks before the member's last timeout or dismissal are spent.
async fn suggestions<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    caller: UserId,
    community: CommunityId,
    now: OffsetDateTime,
    settings: EscalationSettings,
    only: Option<UserId>,
) -> Result<Vec<EscalationSuggestion>, AppError> {
    let since = now - time::Duration::hours(i64::from(settings.window_hours));
    let rows = sqlx::query(
        "SELECT u.id,u.username,count(*) AS block_records,\
         sum(COALESCE((a.details->>'count')::bigint,1))::bigint AS blocked_attempts,\
         max(a.created_at) AS last_blocked_at \
         FROM community_audit_log a \
         JOIN communities c ON c.id=a.community_id \
         JOIN community_members m ON m.community_id=a.community_id AND m.user_id=a.actor_id \
         JOIN users u ON u.id=a.actor_id \
         WHERE a.community_id=$1 AND a.event_type='spam.message_blocked' AND a.created_at>=$2 \
         AND ($5::uuid IS NULL OR u.id=$5) AND u.id<>$3 AND u.id<>c.owner_id \
         AND community_has_permission($3,$1,16) \
         AND ($3=c.owner_id OR \
           COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$1 AND mr.user_id=$3 AND NOT r.is_default),2147483647) \
           < COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$1 AND mr.user_id=u.id AND NOT r.is_default),2147483647)) \
         AND NOT EXISTS (SELECT 1 FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=u.id AND t.expires_at>$4) \
         AND a.created_at > COALESCE((SELECT max(x.created_at) FROM community_audit_log x WHERE x.community_id=$1 AND x.details->>'user_id'=u.id::text AND x.event_type IN ('member.timed_out','escalation.dismissed')),'-infinity'::timestamptz) \
         GROUP BY u.id,u.username HAVING count(*)>=$6 \
         ORDER BY max(a.created_at) DESC,u.id DESC LIMIT 50",
    )
    .bind(community.as_uuid())
    .bind(since)
    .bind(caller.as_uuid())
    .bind(now)
    .bind(only.map(|id| id.as_uuid()))
    .bind(i64::from(settings.block_threshold))
    .fetch_all(executor)
    .await
    .map_err(db_error)?;
    rows.iter()
        .map(|r| {
            Ok(EscalationSuggestion {
                id: r.try_get("id").map_err(db_error)?,
                username: r.try_get("username").map_err(db_error)?,
                block_records: r.try_get("block_records").map_err(db_error)?,
                blocked_attempts: r.try_get("blocked_attempts").map_err(db_error)?,
                last_blocked_at: r.try_get("last_blocked_at").map_err(db_error)?,
            })
        })
        .collect()
}

pub(crate) async fn escalation_suggestions(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    now: OffsetDateTime,
) -> Result<EscalationSuggestions, AppError> {
    require_moderator(pool, caller, community).await?;
    let settings = stored_settings(pool, community).await?;
    let members = if settings.enabled {
        suggestions(pool, caller, community, now, settings, None).await?
    } else {
        Vec::new()
    };
    Ok(EscalationSuggestions {
        settings: EscalationSettingsSummary {
            enabled: settings.enabled,
            window_hours: settings.window_hours,
            timeout_minutes: settings.timeout_minutes,
        },
        members,
    })
}

pub(crate) async fn dismiss_suggestion(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    member: UserId,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    // Serializes two moderators dismissing the same suggestion.
    sqlx::query("SELECT 1 FROM communities WHERE id=$1 FOR UPDATE")
        .bind(community.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
    require_moderator(&mut *tx, caller, community).await?;
    let settings = stored_settings(&mut *tx, community).await?;
    let current = settings.enabled
        && !suggestions(&mut *tx, caller, community, now, settings, Some(member))
            .await?
            .is_empty();
    if current {
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'escalation.dismissed',jsonb_build_object('user_id',$4::uuid),clock_timestamp())")
            .bind(Uuid::now_v7())
            .bind(community.as_uuid())
            .bind(caller.as_uuid())
            .bind(member.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)
}

pub(crate) async fn list_notes(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    subject: UserId,
    before: Option<ReportCursor>,
    limit: usize,
) -> Result<MemberNotePage, AppError> {
    require_moderator(pool, caller, community).await?;
    let rows = sqlx::query(
        "SELECT n.id,n.body,n.created_at,u.username AS author_username,\
         (n.author_id IS NOT DISTINCT FROM $2 OR c.owner_id=$2) AS can_delete \
         FROM community_member_notes n JOIN communities c ON c.id=n.community_id \
         LEFT JOIN users u ON u.id=n.author_id \
         WHERE n.community_id=$1 AND community_has_permission($2,n.community_id,16) AND n.subject_id=$3 \
         AND ($4::timestamptz IS NULL OR (n.created_at,n.id)<($4,$5)) \
         ORDER BY n.created_at DESC,n.id DESC LIMIT $6",
    )
    .bind(community.as_uuid())
    .bind(caller.as_uuid())
    .bind(subject.as_uuid())
    .bind(before.map(|c| c.created_at))
    .bind(before.map(|c| c.id))
    .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
    .fetch_all(pool)
    .await
    .map_err(db_error)?;
    let has_more = rows.len() > limit;
    let notes = rows
        .iter()
        .take(limit)
        .map(|r| {
            Ok(MemberNote {
                id: r.try_get("id").map_err(db_error)?,
                author_username: r.try_get("author_username").map_err(db_error)?,
                body: r.try_get("body").map_err(db_error)?,
                created_at: r.try_get("created_at").map_err(db_error)?,
                can_delete: r.try_get("can_delete").map_err(db_error)?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let next_cursor = notes.last().filter(|_| has_more).map(|n| ReportCursor {
        created_at: n.created_at,
        id: n.id,
    });
    Ok(MemberNotePage { notes, next_cursor })
}

pub(crate) async fn add_note(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    subject: UserId,
    note: Uuid,
    body: &str,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    // Serializes the per-member limit and permission changes.
    sqlx::query("SELECT 1 FROM communities WHERE id=$1 FOR UPDATE")
        .bind(community.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
    require_moderator(&mut *tx, caller, community).await?;
    let existing = sqlx::query(
        "SELECT community_id=$2 AND subject_id=$3 AND author_id IS NOT DISTINCT FROM $4 AND body=$5 AS same \
         FROM community_member_notes WHERE id=$1",
    )
    .bind(note)
    .bind(community.as_uuid())
    .bind(subject.as_uuid())
    .bind(caller.as_uuid())
    .bind(body)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    if let Some(row) = existing {
        return if row.try_get("same").map_err(db_error)? {
            Ok(())
        } else {
            Err(AppError::IdempotencyConflict)
        };
    }
    let known: bool = sqlx::query_scalar(concat!(
        subjects!(),
        "SELECT EXISTS (SELECT 1 FROM subjects s JOIN users u ON u.id=s.id WHERE s.id=$2 AND u.deleted_at IS NULL)"
    ))
    .bind(community.as_uuid())
    .bind(subject.as_uuid())
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    if !known {
        return Err(AppError::NotFound);
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM community_member_notes WHERE community_id=$1 AND subject_id=$2",
    )
    .bind(community.as_uuid())
    .bind(subject.as_uuid())
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    if count >= MAX_NOTES_PER_MEMBER {
        return Err(AppError::MemberNoteLimit);
    }
    sqlx::query(
        "INSERT INTO community_member_notes(id,community_id,subject_id,author_id,body) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(note)
    .bind(community.as_uuid())
    .bind(subject.as_uuid())
    .bind(caller.as_uuid())
    .bind(body)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit_note(
        &mut tx,
        caller,
        community,
        subject,
        note,
        "member.note_added",
    )
    .await?;
    tx.commit().await.map_err(db_error)
}

pub(crate) async fn delete_note(
    pool: &PgPool,
    caller: UserId,
    community: CommunityId,
    subject: UserId,
    note: Uuid,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    require_moderator(&mut *tx, caller, community).await?;
    let deleted = sqlx::query(
        "DELETE FROM community_member_notes n USING communities c \
         WHERE n.id=$1 AND n.community_id=$2 AND n.subject_id=$3 AND c.id=n.community_id \
         AND (n.author_id=$4 OR c.owner_id=$4)",
    )
    .bind(note)
    .bind(community.as_uuid())
    .bind(subject.as_uuid())
    .bind(caller.as_uuid())
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if deleted.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    audit_note(
        &mut tx,
        caller,
        community,
        subject,
        note,
        "member.note_deleted",
    )
    .await?;
    tx.commit().await.map_err(db_error)
}

/// The audit entry identifies the note but never copies its text.
async fn audit_note(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    caller: UserId,
    community: CommunityId,
    subject: UserId,
    note: Uuid,
    event_type: &str,
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,$4,jsonb_build_object('user_id',$5::uuid,'note_id',$6::uuid),now())")
        .bind(Uuid::now_v7())
        .bind(community.as_uuid())
        .bind(caller.as_uuid())
        .bind(event_type)
        .bind(subject.as_uuid())
        .bind(note)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}
