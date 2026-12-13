//! Runtime configuration, read from environment variables.

mod accounts;
mod attachments;
mod limits;
mod server;
mod services;
mod types;
pub use types::*;

use std::{collections::HashSet, fmt, net::SocketAddr, num::NonZeroUsize};

use rustchat_application::auth::RegistrationPolicy;
use rustchat_application::{
    ports::RateLimitRule,
    ratelimit::{ApiRateLimitConfig, RateLimitConfig},
};
use rustchat_domain::identity::UserId;
use rustchat_http::ClientIpSource;
use uuid::Uuid;

const DEFAULT_BIND: &str = "127.0.0.1:8080";
const DEFAULT_DB_MAX_CONNECTIONS: u32 = 10;
const DEFAULT_GROUP_MEMBER_LIMIT: usize = 100;
const MAX_GROUP_MEMBER_LIMIT: usize = 500;
const DEFAULT_SESSION_IDLE_DAYS: i64 = 7;
const MAX_SESSION_IDLE_DAYS: i64 = 30;
const MAX_RATE_LIMIT: u32 = 100_000;
const DEFAULT_ATTACHMENT_MAX_MIB: u64 = 25;
const MAX_ATTACHMENT_MAX_MIB: u64 = 100;
const DEFAULT_ATTACHMENT_QUOTA_GIB: u64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub bind_addr: SocketAddr,
    pub database_url: DatabaseUrl,
    pub db_max_connections: u32,
    pub registration: RegistrationPolicy,
    pub admin_user_ids: HashSet<UserId>,
    pub allowed_origins: Vec<String>,
    pub cookie_secure: bool,
    pub client_ip: ClientIpSource,
    pub group_member_limit: usize,
    /// Sessions end after this long without activity (and at the 30-day absolute limit).
    pub session_idle_timeout: time::Duration,
    pub rate_limits: RateLimitConfig,
    /// Per-user budgets for general API traffic (per server process).
    pub api_rate_limits: ApiRateLimitConfig,
    pub email: Option<EmailConfig>,
    /// Present when an encryption key is configured, which enables TOTP enrolment.
    pub mfa: Option<MfaConfig>,
    pub object_storage: Option<ObjectStorageConfig>,
    pub web_push: Option<WebPushConfig>,
    pub livekit: Option<LiveKitConfig>,
    pub video_enabled: bool,
    pub video_limit: u32,
    pub attachment_max_file_bytes: i64,
    pub attachment_quota_bytes: i64,
    /// When set, every completed upload is streamed to clamd and refused unless clean.
    pub malware_scanner: Option<MalwareScannerConfig>,
}

/// Reads one setting by name.
type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

impl Config {
    /// Build configuration from a lookup function (injectable for tests).
    /// Settings are checked in this order, so the first invalid one is the one reported.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let lookup: Lookup<'_> = &lookup;
        let bind_addr = server::bind_addr(lookup)?;
        let database_url = DatabaseUrl::from_lookup(&lookup)?;
        let db_max_connections = server::db_max_connections(lookup)?;
        let registration = accounts::registration(lookup)?;
        let admin_user_ids = accounts::admin_user_ids(lookup)?;
        let group_member_limit = accounts::group_member_limit(lookup)?;
        let session_idle_timeout = accounts::session_idle_timeout(lookup)?;
        let rate_limits = limits::rate_limits(lookup)?;
        let mfa = accounts::mfa(lookup)?;
        let api_rate_limits = limits::api_rate_limits(lookup)?;
        let allowed_origins = server::allowed_origins(lookup)?;
        let cookie_secure = server::cookie_secure(lookup)?;
        let client_ip = server::client_ip(lookup)?;
        let email = services::email(lookup)?;
        let object_storage = services::object_storage(lookup, cookie_secure)?;
        let web_push = services::web_push(lookup)?;
        let livekit = services::livekit(lookup, cookie_secure)?;
        let video_enabled = services::video_enabled(lookup)?;
        let video_limit = services::video_limit(lookup)?;
        let attachment_max_file_bytes = attachments::max_file_bytes(lookup)?;
        let attachment_quota_bytes = attachments::quota_bytes(lookup)?;
        let malware_scanner = attachments::malware_scanner(lookup, object_storage.is_some())?;

        Ok(Self {
            bind_addr,
            database_url,
            db_max_connections,
            registration,
            admin_user_ids,
            allowed_origins,
            cookie_secure,
            client_ip,
            group_member_limit,
            session_idle_timeout,
            rate_limits,
            api_rate_limits,
            email,
            mfa,
            object_storage,
            web_push,
            livekit,
            video_enabled,
            video_limit,
            attachment_max_file_bytes,
            attachment_quota_bytes,
            malware_scanner,
        })
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }
}

#[cfg(test)]
mod tests;
