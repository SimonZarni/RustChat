//! Account deactivation and deletion, each in one transaction.

use rustchat_application::error::AppError;
use rustchat_domain::identity::{UserId, Username};
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::postgres::db_error;

pub(super) async fn deactivate_account(
    pool: &PgPool,
    user_id: UserId,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    let owner: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM communities WHERE owner_id = $1)")
            .bind(user_id.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    if owner {
        return Err(AppError::AccountOwnsCommunities);
    }
    let changed =
        sqlx::query("UPDATE users SET deactivated_at = $2 WHERE id = $1 AND deleted_at IS NULL")
            .bind(user_id.as_uuid())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    if changed.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    sqlx::query("UPDATE sessions SET revoked_at = $2 WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(user_id.as_uuid())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)
}

pub(super) async fn delete_account(
    pool: &PgPool,
    user_id: UserId,
    tombstone_username: &Username,
    unusable_password_hash: &str,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_error)?;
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
    sqlx::query("UPDATE sessions SET revoked_at = $2 WHERE user_id = $1 AND revoked_at IS NULL")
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
