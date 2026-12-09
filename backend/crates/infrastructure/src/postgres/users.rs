//! User accounts, profiles and credentials.

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{
        AdminUser, AuditPage, CreateUserOutcome, EmailStatus, NewUser, TokenDigest,
        UserCredentials, UserRepository, VerifyEmailOutcome,
    },
};
use rustchat_domain::identity::{
    ProfilePrivacy, ProfileVisibility, User, UserId, UserProfile, Username,
};
use sqlx::{PgPool, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::{
    db_error,
    rows::{admin_user_from, audit_page, user_from, username_from},
};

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
