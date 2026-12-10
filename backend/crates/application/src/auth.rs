//! Account registration, login and session management use cases.

mod account;
mod admin;
mod email;
mod profile;
mod sessions;
mod signin;

use std::{collections::HashSet, net::IpAddr, sync::Arc};

use rustchat_domain::identity::{
    EmailAddress, PlainPassword, ProfilePrivacy, Session, SessionId, User, UserId, UserProfile,
    Username,
};
use time::{Duration, OffsetDateTime};

mod mfa;
pub use mfa::{LoginOutcome, MfaStatus, TotpEnrollment};

use crate::{
    error::AppError,
    ports::{
        Clock, CreateUserOutcome, EmailDelivery, EmailStatus, NewSession, NewUser, PasswordHasher,
        RateLimitDecision, RateLimitRule, RateLimiter, SessionRepository, TokenService,
        UserRepository, VerifyEmailOutcome,
    },
    ratelimit::{RateLimitConfig, login_ip_key, login_user_key, register_ip_key},
};

/// How long an emailed verification link works.
const EMAIL_VERIFICATION_TTL: Duration = Duration::hours(24);
/// Verification emails a user may request per hour.
const EMAIL_VERIFICATION_SENDS_PER_HOUR: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationPolicy {
    Open,
    Closed,
}

#[derive(Debug, Clone, Copy)]
pub struct AuthConfig {
    pub registration: RegistrationPolicy,
    pub session_ttl: Duration,
    pub rate_limits: RateLimitConfig,
}

/// Idle timeout and token rotation policy for sessions.
///
/// The absolute lifetime is `AuthConfig::session_ttl`. A session also ends
/// after `idle_timeout` without activity, and its cookie token is replaced
/// every `rotation_interval`; the previous token keeps working for
/// `rotation_grace` so parallel in-flight requests are not signed out.
#[derive(Debug, Clone, Copy)]
pub struct SessionLifecycle {
    pub idle_timeout: Duration,
    pub rotation_interval: Duration,
    pub rotation_grace: Duration,
    /// Activity is written at most this often, to avoid a write per request.
    pub touch_interval: Duration,
}

impl Default for SessionLifecycle {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::days(7),
            rotation_interval: Duration::hours(24),
            rotation_grace: Duration::seconds(60),
            touch_interval: Duration::minutes(5),
        }
    }
}

/// The authenticated principal for a request.
#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user: User,
    pub session_id: SessionId,
}

pub struct LoginResult {
    pub user: User,
    /// Secret bearer value to place in the session cookie. Shown once.
    pub token: String,
    pub session: Session,
}

impl std::fmt::Debug for LoginResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginResult")
            .field("user", &self.user)
            .field("token", &"<redacted>")
            .field("session", &self.session)
            .finish()
    }
}

/// A request's principal, plus a replacement cookie token when this request
/// rotated the session token. The token is secret and redacted from `Debug`.
pub struct AuthenticatedRequest {
    pub context: AuthContext,
    pub rotated_token: Option<String>,
}

impl std::fmt::Debug for AuthenticatedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthenticatedRequest")
            .field("context", &self.context)
            .field(
                "rotated_token",
                &self.rotated_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

pub struct SessionInfo {
    pub session: Session,
    pub is_current: bool,
}

pub struct AuthService {
    users: Arc<dyn UserRepository>,
    sessions: Arc<dyn SessionRepository>,
    hasher: Arc<dyn PasswordHasher>,
    tokens: Arc<dyn TokenService>,
    clock: Arc<dyn Clock>,
    limiter: Arc<dyn RateLimiter>,
    instance_admin_ids: HashSet<UserId>,
    email_delivery: Option<Arc<dyn EmailDelivery>>,
    public_url: Option<String>,
    lifecycle: SessionLifecycle,
    mfa: Option<(
        Arc<dyn crate::ports::MfaRepository>,
        Arc<dyn crate::ports::TotpEngine>,
    )>,
    config: AuthConfig,
}

impl AuthService {
    pub fn new(
        users: Arc<dyn UserRepository>,
        sessions: Arc<dyn SessionRepository>,
        hasher: Arc<dyn PasswordHasher>,
        tokens: Arc<dyn TokenService>,
        clock: Arc<dyn Clock>,
        limiter: Arc<dyn RateLimiter>,
        config: AuthConfig,
    ) -> Self {
        Self {
            users,
            sessions,
            hasher,
            tokens,
            clock,
            limiter,
            instance_admin_ids: HashSet::new(),
            email_delivery: None,
            public_url: None,
            lifecycle: SessionLifecycle::default(),
            mfa: None,
            config,
        }
    }

    pub fn with_session_lifecycle(mut self, lifecycle: SessionLifecycle) -> Self {
        self.lifecycle = lifecycle;
        self
    }

    pub fn with_instance_admins(mut self, admin_ids: impl IntoIterator<Item = UserId>) -> Self {
        self.instance_admin_ids = admin_ids.into_iter().collect();
        self
    }

    /// Fail with `RateLimited` if `key` has exhausted its budget.
    async fn enforce(
        &self,
        key: &str,
        rule: RateLimitRule,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        match self.limiter.check(key, rule, now).await? {
            RateLimitDecision::Allowed => Ok(()),
            RateLimitDecision::Limited { retry_after } => Err(AppError::RateLimited {
                // Round up so a client that waits this long is not refused again.
                retry_after_secs: u64::try_from(retry_after.whole_seconds())
                    .unwrap_or(0)
                    .saturating_add(u64::from(retry_after.subsec_nanoseconds() > 0))
                    .max(1),
            }),
        }
    }
}

#[cfg(test)]
mod tests;
