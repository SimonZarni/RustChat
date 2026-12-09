//! Account registration, login and session management use cases.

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

    fn require_instance_admin(&self, actor: UserId) -> Result<(), AppError> {
        self.instance_admin_ids
            .contains(&actor)
            .then_some(())
            .ok_or(AppError::InstanceAdminRequired)
    }

    pub async fn list_instance_users(
        &self,
        actor: UserId,
    ) -> Result<Vec<crate::ports::AdminUser>, AppError> {
        self.require_instance_admin(actor)?;
        let mut users = self.users.list_admin_users(100).await?;
        for user in &mut users {
            user.is_instance_admin = self.instance_admin_ids.contains(&user.user.id);
        }
        Ok(users)
    }

    /// Instance administration history, newest first. Administrators only.
    pub async fn list_instance_audit(
        &self,
        actor: UserId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<crate::ports::AuditPage, AppError> {
        self.require_instance_admin(actor)?;
        self.users
            .list_admin_audit(before, limit.clamp(1, 100))
            .await
    }

    pub async fn set_user_suspended(
        &self,
        actor: UserId,
        target: UserId,
        suspended: bool,
    ) -> Result<crate::ports::AdminUser, AppError> {
        self.require_instance_admin(actor)?;
        if actor == target {
            return Err(AppError::CannotSuspendSelf);
        }
        if self.instance_admin_ids.contains(&target) {
            return Err(AppError::CannotModifyInstanceAdmin);
        }
        let mut user = self
            .users
            .set_user_suspended(actor, target, suspended, self.clock.now())
            .await?;
        user.is_instance_admin = false;
        Ok(user)
    }

    pub fn with_email_delivery(
        mut self,
        delivery: Arc<dyn EmailDelivery>,
        public_url: String,
    ) -> Self {
        self.email_delivery = Some(delivery);
        self.public_url = Some(public_url.trim_end_matches('/').to_owned());
        self
    }

    fn email_delivery(&self) -> Result<(&dyn EmailDelivery, &str), AppError> {
        let delivery = self
            .email_delivery
            .as_deref()
            .ok_or(AppError::EmailUnavailable)?;
        let public_url = self
            .public_url
            .as_deref()
            .ok_or(AppError::EmailUnavailable)?;
        Ok((delivery, public_url))
    }

    pub async fn request_password_reset(
        &self,
        client_ip: IpAddr,
        raw_email: &str,
    ) -> Result<(), AppError> {
        let (delivery, public_url) = self.email_delivery()?;
        let now = self.clock.now();
        let ip_key = login_ip_key(client_ip).replace("login:", "recovery:");
        let ip_rule = self.config.rate_limits.login_per_ip;
        let email_rule = self.config.rate_limits.login_failures_per_user;
        self.enforce(&ip_key, ip_rule, now).await?;
        self.limiter.record(&ip_key, ip_rule, now).await?;

        let email = EmailAddress::parse(raw_email)?;
        let email_digest = self.tokens.digest(email.as_str());
        let email_key = format!("recovery:email:{:02x?}", email_digest.0);
        self.enforce(&email_key, email_rule, now).await?;
        self.limiter.record(&email_key, email_rule, now).await?;

        let token = self.tokens.generate();
        let raw = token.raw;
        let digest = token.digest;
        let expires_at = now + Duration::hours(1);
        if self
            .users
            .issue_password_reset_token(&email, digest, now, expires_at)
            .await?
        {
            let link = format!("{public_url}/reset-password?token={raw}");
            if delivery
                .send(
                    &email,
                    "Reset your RustChat password",
                    &format!("Reset your password by opening this link:\n\n{link}\n\nThis link expires in one hour. If you did not request it, you can ignore this message."),
                )
                .await
                .is_err()
            {
                tracing::warn!("password reset email delivery failed");
            }
        }
        Ok(())
    }

    /// The caller's recovery address and whether it is verified.
    pub async fn email_status(&self, user_id: UserId) -> Result<EmailStatus, AppError> {
        self.users.email_status(user_id).await
    }

    /// Set or clear the recovery address after re-checking the password. A new
    /// address starts unverified; a verification link is sent when email
    /// delivery is configured.
    pub async fn set_email(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
        email: Option<&str>,
    ) -> Result<EmailStatus, AppError> {
        let email = email
            .filter(|value| !value.trim().is_empty())
            .map(EmailAddress::parse)
            .transpose()?;
        self.verify_current_password(auth, client_ip, current_password)
            .await?;
        self.users.set_email(auth.user.id, email.as_ref()).await?;
        if let (Some(email), true) = (email, self.email_delivery.is_some())
            && let Err(error) = self.send_email_verification(auth.user.id, &email).await
        {
            tracing::warn!(%error, "verification email could not be sent");
        }
        self.users.email_status(auth.user.id).await
    }

    /// Send a fresh verification link to the caller's unverified address.
    /// Does nothing when there is no address or it is already verified.
    pub async fn resend_email_verification(&self, auth: &AuthContext) -> Result<(), AppError> {
        self.email_delivery()?;
        let now = self.clock.now();
        let rule = RateLimitRule {
            max: EMAIL_VERIFICATION_SENDS_PER_HOUR,
            window: Duration::hours(1),
        };
        let key = format!("email-verify:user:{}", auth.user.id.as_uuid());
        self.enforce(&key, rule, now).await?;
        self.limiter.record(&key, rule, now).await?;
        let status = self.users.email_status(auth.user.id).await?;
        match status.address {
            Some(address) if !status.verified => {
                self.send_email_verification(auth.user.id, &address).await
            }
            _ => Ok(()),
        }
    }

    /// Confirm an address from the emailed link. The link is single-use and
    /// works from any browser, so it does not require a session.
    pub async fn verify_email(&self, client_ip: IpAddr, raw_token: &str) -> Result<(), AppError> {
        if raw_token.len() > 128 || raw_token.is_empty() {
            return Err(AppError::InvalidAccountToken);
        }
        let now = self.clock.now();
        let rule = self.config.rate_limits.login_per_ip;
        let key = login_ip_key(client_ip).replace("login:", "verify:");
        self.enforce(&key, rule, now).await?;
        self.limiter.record(&key, rule, now).await?;
        let digest = self.tokens.digest(raw_token);
        match self.users.verify_email_with_token(digest, now).await? {
            VerifyEmailOutcome::Verified => Ok(()),
            VerifyEmailOutcome::Invalid => Err(AppError::InvalidAccountToken),
            VerifyEmailOutcome::AddressInUse => Err(AppError::EmailAddressInUse),
        }
    }

    async fn send_email_verification(
        &self,
        user_id: UserId,
        email: &EmailAddress,
    ) -> Result<(), AppError> {
        let (delivery, public_url) = self.email_delivery()?;
        let now = self.clock.now();
        let token = self.tokens.generate();
        if !self
            .users
            .issue_email_verification_token(
                user_id,
                email,
                token.digest,
                now,
                now + EMAIL_VERIFICATION_TTL,
            )
            .await?
        {
            return Ok(());
        }
        let link = format!("{public_url}/verify-email?token={}", token.raw);
        delivery
            .send(
                email,
                "Confirm your RustChat email address",
                &format!("Confirm this address for your RustChat account by opening this link:\n\n{link}\n\nThis link expires in 24 hours. If you did not expect this message, you can ignore it."),
            )
            .await
    }

    pub async fn complete_password_reset(
        &self,
        raw_token: &str,
        new_password: String,
    ) -> Result<(), AppError> {
        if raw_token.len() > 128 || raw_token.is_empty() {
            return Err(AppError::InvalidAccountToken);
        }
        let password = PlainPassword::parse_new(new_password)?;
        let hash = self.hasher.hash(password).await?;
        let digest = self.tokens.digest(raw_token);
        if self
            .users
            .reset_password_with_token(digest, hash, self.clock.now())
            .await?
        {
            Ok(())
        } else {
            Err(AppError::InvalidAccountToken)
        }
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

    pub async fn register(
        &self,
        client_ip: IpAddr,
        username: &str,
        password: String,
    ) -> Result<User, AppError> {
        self.register_with_email(client_ip, username, None, password)
            .await
    }

    pub async fn register_with_email(
        &self,
        client_ip: IpAddr,
        username: &str,
        email: Option<&str>,
        password: String,
    ) -> Result<User, AppError> {
        if self.config.registration == RegistrationPolicy::Closed {
            return Err(AppError::RegistrationClosed);
        }
        // Every attempt counts, including invalid ones, so bulk probing of
        // username availability is bounded too. Checked before any hashing.
        let now = self.clock.now();
        let rule = self.config.rate_limits.register_per_ip;
        let key = register_ip_key(client_ip);
        self.enforce(&key, rule, now).await?;
        self.limiter.record(&key, rule, now).await?;

        let username = Username::parse(username)?;
        let email = email.map(EmailAddress::parse).transpose()?;
        let password = PlainPassword::parse_new(password)?;
        let password_hash = self.hasher.hash(password).await?;

        let user = User {
            id: UserId::new(),
            username,
            created_at: self.clock.now(),
        };
        let outcome = self
            .users
            .create(NewUser {
                id: user.id,
                username: user.username.clone(),
                email: email.clone(),
                password_hash,
                created_at: user.created_at,
            })
            .await?;
        match outcome {
            CreateUserOutcome::Created => {
                // Best effort: the account exists either way, and the owner can
                // ask for another email from their settings.
                if let (Some(email), true) = (email, self.email_delivery.is_some())
                    && let Err(error) = self.send_email_verification(user.id, &email).await
                {
                    tracing::warn!(%error, "verification email could not be sent at registration");
                }
                Ok(user)
            }
            CreateUserOutcome::UsernameTaken => Err(AppError::UsernameTaken),
            CreateUserOutcome::EmailTaken => Err(AppError::EmailTaken),
        }
    }

    pub async fn profile(&self, user_id: UserId) -> Result<UserProfile, AppError> {
        self.users.get_profile(user_id).await
    }

    pub async fn user_profile(
        &self,
        caller: UserId,
        username: &str,
    ) -> Result<UserProfile, AppError> {
        let username = Username::parse(username)?;
        self.users
            .find_profile_for_caller(caller, &username)
            .await?
            .ok_or(AppError::NotFound)
    }

    pub async fn privacy(&self, user_id: UserId) -> Result<ProfilePrivacy, AppError> {
        self.users.get_privacy(user_id).await
    }

    pub async fn update_privacy(
        &self,
        user_id: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError> {
        self.users.update_privacy(user_id, privacy).await
    }

    pub async fn update_username(&self, user_id: UserId, username: &str) -> Result<User, AppError> {
        let username = Username::parse(username)?;
        self.users.update_username(user_id, &username).await
    }

    pub async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
    ) -> Result<UserProfile, AppError> {
        if display_name.chars().count() > 64 || bio.chars().count() > 280 {
            return Err(AppError::InvalidProfile);
        }
        self.users
            .update_profile(user_id, display_name.trim(), bio.trim(), self.clock.now())
            .await
    }

    /// Verify credentials and start a new session. Unknown users, malformed
    /// usernames and wrong passwords are indistinguishable to the caller.
    ///
    /// Rate limits are enforced before any password work. Every attempt
    /// counts against the client network; failures also count against the
    /// username, and a success clears that username's failures.
    pub async fn login(
        &self,
        client_ip: IpAddr,
        username: &str,
        password: String,
    ) -> Result<LoginResult, AppError> {
        match self.login_step(client_ip, username, password).await? {
            LoginOutcome::Session(result) => Ok(result),
            LoginOutcome::MfaRequired { .. } => Err(AppError::MfaRequired),
        }
    }

    /// The password step of a login: a session, or a challenge when the account
    /// has a second factor. The limits and error behaviour are those of `login`.
    pub async fn login_step(
        &self,
        client_ip: IpAddr,
        username: &str,
        password: String,
    ) -> Result<LoginOutcome, AppError> {
        let now = self.clock.now();
        let limits = self.config.rate_limits;
        let ip_key = login_ip_key(client_ip);
        let user_key = login_user_key(username);
        self.enforce(&ip_key, limits.login_per_ip, now).await?;
        self.enforce(&user_key, limits.login_failures_per_user, now)
            .await?;
        self.limiter
            .record(&ip_key, limits.login_per_ip, now)
            .await?;

        let result = self.verify_and_start_session(username, password).await;
        match &result {
            Err(AppError::InvalidCredentials) => {
                self.limiter
                    .record(&user_key, limits.login_failures_per_user, now)
                    .await?;
            }
            Ok(_) => self.limiter.reset(&user_key).await?,
            Err(_) => {}
        }
        result
    }

    async fn verify_and_start_session(
        &self,
        username: &str,
        password: String,
    ) -> Result<LoginOutcome, AppError> {
        let Some(password) = PlainPassword::from_login_input(password) else {
            return Err(AppError::InvalidCredentials);
        };
        let credentials = match Username::parse(username) {
            Ok(username) => self.users.find_credentials(&username).await?,
            Err(_) => None,
        };
        let Some(credentials) = credentials else {
            self.hasher.verify_dummy(password).await?;
            return Err(AppError::InvalidCredentials);
        };
        if !self
            .hasher
            .verify(password, credentials.password_hash)
            .await?
        {
            return Err(AppError::InvalidCredentials);
        }

        if self.requires_second_factor(credentials.user.id).await? {
            let challenge = self.start_mfa_challenge(credentials.user.id).await?;
            return Ok(LoginOutcome::MfaRequired { challenge });
        }
        Ok(LoginOutcome::Session(
            self.start_session(credentials.user).await?,
        ))
    }

    /// Issue a session for a fully authenticated user.
    async fn start_session(&self, user: User) -> Result<LoginResult, AppError> {
        // A new random token is issued on every login; a client-supplied
        // session identifier is never accepted, preventing fixation.
        let now = self.clock.now();
        let token = self.tokens.generate();
        let session = Session {
            id: SessionId::new(),
            user_id: user.id,
            created_at: now,
            expires_at: now + self.config.session_ttl,
        };
        self.sessions
            .insert(NewSession {
                session: session.clone(),
                token_digest: token.digest,
            })
            .await?;
        Ok(LoginResult {
            user,
            token: token.raw,
            session,
        })
    }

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

    async fn find_live_session(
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

    /// Change credentials after proving knowledge of the current password.
    /// The current browser remains signed in; every other session is revoked
    /// in the same database transaction as the password update.
    pub async fn change_password(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
        new_password: String,
    ) -> Result<(), AppError> {
        let now = self.clock.now();
        let ip_key = login_ip_key(client_ip);
        let user_key = login_user_key(auth.user.username.as_str());
        self.enforce(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;
        self.enforce(
            &user_key,
            self.config.rate_limits.login_failures_per_user,
            now,
        )
        .await?;
        self.limiter
            .record(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;

        let Some(current_password) = PlainPassword::from_login_input(current_password) else {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            return Err(AppError::InvalidCredentials);
        };
        let credentials = self
            .users
            .find_credentials(&auth.user.username)
            .await?
            .ok_or(AppError::Unauthenticated)?;
        if !self
            .hasher
            .verify(current_password, credentials.password_hash)
            .await?
        {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            return Err(AppError::InvalidCredentials);
        }

        let new_password = PlainPassword::parse_new(new_password)?;
        let password_hash = self.hasher.hash(new_password).await?;
        self.sessions
            .update_password_and_revoke_other_sessions(
                auth.user.id,
                auth.session_id,
                password_hash,
                self.clock.now(),
            )
            .await?;
        self.limiter.reset(&user_key).await?;
        Ok(())
    }

    pub async fn deactivate_account(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
    ) -> Result<(), AppError> {
        self.verify_current_password(auth, client_ip, current_password)
            .await?;
        self.users
            .deactivate_account(auth.user.id, self.clock.now())
            .await
    }

    pub async fn delete_account(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
    ) -> Result<(), AppError> {
        self.verify_current_password(auth, client_ip, current_password)
            .await?;
        let opaque_secret = format!("deleted-{}", self.tokens.generate().raw);
        let unusable_password_hash = self
            .hasher
            .hash(PlainPassword::parse_new(opaque_secret)?)
            .await?;
        let compact_id = auth.user.id.as_uuid().simple().to_string();
        let tombstone_username = Username::parse(&format!("deleted_{}", &compact_id[..24]))?;
        self.users
            .delete_account(
                auth.user.id,
                &tombstone_username,
                &unusable_password_hash,
                self.clock.now(),
            )
            .await
    }

    async fn verify_current_password(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        raw: String,
    ) -> Result<(), AppError> {
        let now = self.clock.now();
        let ip_key = login_ip_key(client_ip);
        let user_key = login_user_key(auth.user.username.as_str());
        self.enforce(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;
        self.enforce(
            &user_key,
            self.config.rate_limits.login_failures_per_user,
            now,
        )
        .await?;
        self.limiter
            .record(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;
        let Some(password) = PlainPassword::from_login_input(raw) else {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            return Err(AppError::InvalidCredentials);
        };
        let credentials = self
            .users
            .find_credentials(&auth.user.username)
            .await?
            .ok_or(AppError::Unauthenticated)?;
        if self
            .hasher
            .verify(password, credentials.password_hash)
            .await?
        {
            self.limiter.reset(&user_key).await?;
            Ok(())
        } else {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            Err(AppError::InvalidCredentials)
        }
    }
}

#[cfg(test)]
mod tests;
