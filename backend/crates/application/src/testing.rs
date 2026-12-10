//! In-memory fakes for application unit tests.

mod mfa;
mod services;
mod sessions;
mod users;
pub use mfa::*;
pub use services::*;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use rustchat_domain::identity::{
    PlainPassword, ProfilePrivacy, ProfileVisibility, Session, SessionId, User, UserId, Username,
};
use time::{Duration, OffsetDateTime};

use crate::{
    auth::{AuthConfig, AuthService, RegistrationPolicy},
    error::AppError,
    ports::*,
    ratelimit::RateLimitConfig,
};

/// Activity and token-rotation bookkeeping for a fake session.
struct SessionMeta {
    last_seen_at: OffsetDateTime,
    token_rotated_at: OffsetDateTime,
    previous: Option<(TokenDigest, OffsetDateTime)>,
}

struct VerificationToken {
    digest: TokenDigest,
    user_id: UserId,
    email: rustchat_domain::identity::EmailAddress,
    expires_at: OffsetDateTime,
    used: bool,
}

struct Challenge {
    digest: TokenDigest,
    user_id: UserId,
    expires_at: OffsetDateTime,
    attempts: i32,
}

#[derive(Default)]
struct Store {
    totp: HashMap<UserId, TotpRecord>,
    recovery_codes: Vec<(UserId, TokenDigest, bool)>,
    challenges: Vec<Challenge>,
    emails: HashMap<
        UserId,
        (
            rustchat_domain::identity::EmailAddress,
            Option<OffsetDateTime>,
        ),
    >,
    verification_tokens: Vec<VerificationToken>,
    users: Vec<(User, String)>,
    sessions: Vec<(Session, TokenDigest, bool)>,
    session_meta: HashMap<SessionId, SessionMeta>,
    privacy: HashMap<UserId, ProfilePrivacy>,
    deactivated: HashSet<UserId>,
    suspended: HashMap<UserId, OffsetDateTime>,
    deleted: HashSet<UserId>,
}

#[derive(Clone, Default)]
pub struct FakeStore(Arc<Mutex<Store>>);

pub struct Harness {
    pub emails: Arc<FakeEmail>,
    pub auth: AuthService,
    pub hasher: Arc<FakeHasher>,
    pub clock: Arc<FakeClock>,
    pub ttl: Duration,
}

impl Harness {
    pub fn new(registration: RegistrationPolicy) -> Self {
        Self::with_limits(registration, generous_limits())
    }

    pub fn with_limits(registration: RegistrationPolicy, rate_limits: RateLimitConfig) -> Self {
        let store = FakeStore::default();
        let hasher = Arc::new(FakeHasher::default());
        let clock = Arc::new(FakeClock(Mutex::new(OffsetDateTime::UNIX_EPOCH)));
        let ttl = Duration::days(30);
        let emails = Arc::new(FakeEmail::default());
        let auth = AuthService::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            hasher.clone(),
            Arc::new(FakeTokens::default()),
            clock.clone(),
            Arc::new(FakeLimiter::default()),
            AuthConfig {
                registration,
                session_ttl: ttl,
                rate_limits,
            },
        )
        .with_email_delivery(emails.clone(), "https://chat.example.test".to_owned())
        .with_mfa(Arc::new(store), Arc::new(FakeTotp));
        Self {
            emails,
            auth,
            hasher,
            clock,
            ttl,
        }
    }

    pub fn with_lifecycle(mut self, lifecycle: crate::auth::SessionLifecycle) -> Self {
        self.auth = self.auth.with_session_lifecycle(lifecycle);
        self
    }
}
