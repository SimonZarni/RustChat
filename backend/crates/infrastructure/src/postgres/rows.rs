//! Row mappers and lookups shared by several repositories.

use rustchat_application::{
    error::AppError,
    ports::{AdminUser, AuditEvent, AuditPage, AuditUser},
};
use rustchat_domain::identity::{Session, SessionId, User, UserId, Username};
use sqlx::{PgPool, Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use super::db_error;

pub(super) fn username_from(row: &PgRow, column: &str) -> Result<Username, AppError> {
    let raw: String = row.try_get(column).map_err(db_error)?;
    Username::parse(&raw).map_err(AppError::internal)
}

pub(super) fn user_from(
    row: &PgRow,
    id: &str,
    username: &str,
    created_at: &str,
) -> Result<User, AppError> {
    Ok(User {
        id: UserId::from_uuid(row.try_get::<Uuid, _>(id).map_err(db_error)?),
        username: username_from(row, username)?,
        created_at: row
            .try_get::<OffsetDateTime, _>(created_at)
            .map_err(db_error)?,
    })
}

pub(super) fn admin_user_from(row: &PgRow) -> Result<AdminUser, AppError> {
    Ok(AdminUser {
        user: user_from(row, "id", "username", "created_at")?,
        is_instance_admin: false,
        deactivated_at: row.try_get("deactivated_at").map_err(db_error)?,
        suspended_at: row.try_get("suspended_at").map_err(db_error)?,
        deleted_at: row.try_get("deleted_at").map_err(db_error)?,
    })
}

pub(super) fn session_from(row: &PgRow) -> Result<Session, AppError> {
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

/// Builds a page from rows fetched with one extra row to detect a following page.
pub(super) fn audit_page(rows: &[PgRow], limit: usize) -> Result<AuditPage, AppError> {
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

pub(super) async fn conversation_members(pool: &PgPool, id: Uuid) -> Result<Vec<UserId>, AppError> {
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
