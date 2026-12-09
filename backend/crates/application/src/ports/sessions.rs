//! Login sessions.

use async_trait::async_trait;
use rustchat_domain::identity::{Session, SessionId, User, UserId};
use time::OffsetDateTime;

use crate::error::AppError;

use super::TokenDigest;

pub struct NewSession {
    pub session: Session,
    pub token_digest: TokenDigest,
}

/// A session joined with its owner, as found by token digest.
pub struct ActiveSession {
    pub session: Session,
    pub user: User,
    /// Last recorded activity; used for the idle timeout.
    pub last_seen_at: OffsetDateTime,
    /// When the cookie token was last replaced; used to schedule rotation.
    pub token_rotated_at: OffsetDateTime,
    /// The request presented the previous token during its rotation grace period.
    pub via_previous_token: bool,
}

#[async_trait]
pub trait SessionRepository: Send + Sync {
    async fn insert(&self, session: NewSession) -> Result<(), AppError>;
    /// Find a session by token digest that is neither revoked nor expired at `now`.
    async fn find_active(
        &self,
        digest: &TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Option<ActiveSession>, AppError>;
    async fn list_active(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<Vec<Session>, AppError>;
    /// Record activity for the session.
    async fn touch(&self, session_id: SessionId, now: OffsetDateTime) -> Result<(), AppError>;
    /// Replace the session token, keeping `old_digest` valid until `grace_until`.
    /// Succeeds only while `old_digest` is still the current token, so concurrent
    /// rotations of one session cannot both win. Returns whether it rotated.
    async fn rotate_token(
        &self,
        session_id: SessionId,
        old_digest: &TokenDigest,
        new_digest: &TokenDigest,
        now: OffsetDateTime,
        grace_until: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Revoke a session only if it belongs to `user_id`. Returns whether a
    /// session was revoked.
    async fn revoke(
        &self,
        user_id: UserId,
        session_id: SessionId,
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Replace the user's password hash and revoke every other live session
    /// atomically, retaining the session used to authorize the change.
    async fn update_password_and_revoke_other_sessions(
        &self,
        user_id: UserId,
        current_session_id: SessionId,
        password_hash: String,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
}
