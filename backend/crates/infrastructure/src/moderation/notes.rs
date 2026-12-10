//! Private moderator notes about members.

use super::*;

pub(super) const MAX_NOTES_PER_MEMBER: i64 = 100;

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
pub(super) async fn audit_note(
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
