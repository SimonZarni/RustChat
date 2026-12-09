//! Rate-limit policy: authentication endpoints and general API traffic.

use std::{
    net::{IpAddr, Ipv6Addr},
    sync::Arc,
};

use rustchat_domain::identity::UserId;
use time::{Duration, OffsetDateTime};

use crate::{
    error::AppError,
    ports::{Clock, RateLimitDecision, RateLimitRule, RateLimiter},
};

/// Longest username (in characters) used to build a limiter key. Longer
/// inputs are truncated so key size, and therefore memory, stays bounded.
const MAX_KEY_USERNAME_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitConfig {
    /// Login attempts of any outcome per client network. Bounds password
    /// guessing across many usernames and floods of successful logins.
    pub login_per_ip: RateLimitRule,
    /// Failed logins per username across all clients. Bounds distributed
    /// guessing against one account. The trade-off: an attacker can keep a
    /// victim's logins blocked for one window by failing on purpose.
    pub login_failures_per_user: RateLimitRule,
    /// Registration attempts of any outcome per client network.
    pub register_per_ip: RateLimitRule,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            login_per_ip: RateLimitRule {
                max: 30,
                window: Duration::minutes(15),
            },
            login_failures_per_user: RateLimitRule {
                max: 10,
                window: Duration::minutes(15),
            },
            register_per_ip: RateLimitRule {
                max: 5,
                window: Duration::hours(1),
            },
        }
    }
}

/// Classes of authenticated API traffic. Each class has its own per-user budget
/// so a burst of one kind (for example reads while scrolling history) cannot
/// starve another (sending messages).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApiOperation {
    /// `GET`, `HEAD` and `OPTIONS` requests.
    Read,
    /// State-changing requests not covered by a more specific class.
    Write,
    /// Sending a message.
    SendMessage,
    /// Creating a conversation, community, channel, category, role or invite.
    Create,
}

impl ApiOperation {
    fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::SendMessage => "message",
            Self::Create => "create",
        }
    }
}

/// Budgets for general API traffic. Authentication endpoints have their own
/// stricter limits in [`RateLimitConfig`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiRateLimitConfig {
    pub reads_per_user: RateLimitRule,
    pub writes_per_user: RateLimitRule,
    pub messages_per_user: RateLimitRule,
    pub creations_per_user: RateLimitRule,
    /// Requests per client network that fail authentication. Bounds floods of
    /// unauthenticated requests; legitimate clients rarely send any.
    pub unauthenticated_per_ip: RateLimitRule,
}

impl Default for ApiRateLimitConfig {
    fn default() -> Self {
        let per_minute = |max| RateLimitRule {
            max,
            window: Duration::minutes(1),
        };
        Self {
            reads_per_user: per_minute(600),
            writes_per_user: per_minute(120),
            messages_per_user: per_minute(60),
            creations_per_user: RateLimitRule {
                max: 30,
                window: Duration::hours(1),
            },
            unauthenticated_per_ip: per_minute(120),
        }
    }
}

/// Enforces [`ApiRateLimitConfig`] with a [`RateLimiter`]. Every counted
/// request spends budget whether or not it later succeeds, so retry storms
/// cannot bypass the limit.
pub struct ApiRateLimiter {
    limiter: Arc<dyn RateLimiter>,
    clock: Arc<dyn Clock>,
    config: ApiRateLimitConfig,
}

impl ApiRateLimiter {
    pub fn new(
        limiter: Arc<dyn RateLimiter>,
        clock: Arc<dyn Clock>,
        config: ApiRateLimitConfig,
    ) -> Self {
        Self {
            limiter,
            clock,
            config,
        }
    }

    /// Spend one request of `operation` for `user`, or fail with `RateLimited`.
    pub async fn enforce_user(
        &self,
        user: UserId,
        operation: ApiOperation,
    ) -> Result<(), AppError> {
        let rule = match operation {
            ApiOperation::Read => self.config.reads_per_user,
            ApiOperation::Write => self.config.writes_per_user,
            ApiOperation::SendMessage => self.config.messages_per_user,
            ApiOperation::Create => self.config.creations_per_user,
        };
        let key = format!("api:{}:{}", operation.label(), user.as_uuid());
        self.spend(&key, rule).await
    }

    /// Spend one post of an incoming webhook, which shares the per-user message
    /// budget but is counted per webhook so one noisy integration cannot starve
    /// another.
    pub async fn enforce_webhook(
        &self,
        webhook: rustchat_domain::identity::WebhookId,
    ) -> Result<(), AppError> {
        let key = format!("api:webhook:{}", webhook.as_uuid());
        self.spend(&key, self.config.messages_per_user).await
    }

    /// Spend one failed-authentication request for a client network.
    pub async fn enforce_unauthenticated(&self, client_ip: IpAddr) -> Result<(), AppError> {
        let key = format!("api:unauthenticated:{}", ip_bucket(client_ip));
        self.spend(&key, self.config.unauthenticated_per_ip).await
    }

    async fn spend(&self, key: &str, rule: RateLimitRule) -> Result<(), AppError> {
        let now: OffsetDateTime = self.clock.now();
        match self.limiter.check(key, rule, now).await? {
            RateLimitDecision::Allowed => self.limiter.record(key, rule, now).await,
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

/// The network a client is counted under. IPv6 clients are grouped by /64,
/// since a single subscriber can use any address in their prefix.
pub fn ip_bucket(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let mut octets = v6.octets();
            octets[8..].fill(0);
            format!("{}/64", Ipv6Addr::from(octets))
        }
    }
}

pub fn login_ip_key(ip: IpAddr) -> String {
    format!("login:ip:{}", ip_bucket(ip))
}

/// Keyed by the submitted name, case-folded, whether or not an account
/// exists, so limiting never reveals which usernames are registered.
pub fn login_user_key(username: &str) -> String {
    let name: String = username
        .chars()
        .take(MAX_KEY_USERNAME_CHARS)
        .collect::<String>()
        .to_lowercase();
    format!("login:user:{name}")
}

pub fn register_ip_key(ip: IpAddr) -> String {
    format!("register:ip:{}", ip_bucket(ip))
}

#[cfg(test)]
mod tests;
