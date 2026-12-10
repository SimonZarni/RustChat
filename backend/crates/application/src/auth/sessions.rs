//! Session authentication and management.

use super::*;

impl AuthService {
    /// Resolve a session token to its principal, or `Unauthenticated`, without
    /// recording activity or rotating the token. Long-lived connections use
    /// this to re-check that the session is still valid.
    pub async fn authenticate(&self, raw_token: &str) -> Result<AuthContext, AppError> {
        let digest = self.tokens.digest(raw_token);
        let now = self.clock.now();
        Ok(self.find_live_session(&digest, now).await?.0)
    }

    /// Resolve a session token for an HTTP request: enforces the idle timeout,
    /// records activity and rotates the token when it is due.
    pub async fn authenticate_request(
        &self,
        raw_token: &str,
    ) -> Result<AuthenticatedRequest, AppError> {
        let digest = self.tokens.digest(raw_token);
        let now = self.clock.now();
        let (context, active) = self.find_live_session(&digest, now).await?;
        let life = self.lifecycle;
        let mut rotated_token = None;
        if !active.via_previous_token && now - active.token_rotated_at >= life.rotation_interval {
            let token = self.tokens.generate();
            if self
                .sessions
                .rotate_token(
                    context.session_id,
                    &digest,
                    &token.digest,
                    now,
                    now + life.rotation_grace,
                )
                .await?
            {
                rotated_token = Some(token.raw);
            }
        } else if now - active.last_seen_at >= life.touch_interval {
            self.sessions.touch(context.session_id, now).await?;
        }
        Ok(AuthenticatedRequest {
            context,
            rotated_token,
        })
    }

    pub(super) async fn find_live_session(
        &self,
        digest: &crate::ports::TokenDigest,
        now: OffsetDateTime,
    ) -> Result<(AuthContext, crate::ports::ActiveSession), AppError> {
        match self.sessions.find_active(digest, now).await? {
            Some(active)
                if !active.session.is_expired_at(now)
                    && now - active.last_seen_at < self.lifecycle.idle_timeout =>
            {
                let context = AuthContext {
                    user: active.user.clone(),
                    session_id: active.session.id,
                };
                Ok((context, active))
            }
            _ => Err(AppError::Unauthenticated),
        }
    }

    pub async fn logout(&self, auth: &AuthContext) -> Result<(), AppError> {
        self.sessions
            .revoke(auth.user.id, auth.session_id, self.clock.now())
            .await?;
        Ok(())
    }

    pub async fn list_sessions(&self, auth: &AuthContext) -> Result<Vec<SessionInfo>, AppError> {
        let sessions = self
            .sessions
            .list_active(auth.user.id, self.clock.now())
            .await?;
        Ok(sessions
            .into_iter()
            .map(|session| SessionInfo {
                is_current: session.id == auth.session_id,
                session,
            })
            .collect())
    }

    /// Revoke one of the caller's own sessions. A session that does not exist
    /// or belongs to someone else yields `NotFound`.
    pub async fn revoke_session(
        &self,
        auth: &AuthContext,
        session_id: SessionId,
    ) -> Result<(), AppError> {
        let revoked = self
            .sessions
            .revoke(auth.user.id, session_id, self.clock.now())
            .await?;
        if revoked {
            Ok(())
        } else {
            Err(AppError::NotFound)
        }
    }
}
