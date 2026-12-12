//! Configuration value types and errors.

use super::*;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("RUSTCHAT_BIND is not a valid socket address")]
    InvalidBindAddr,
    #[error("DATABASE_URL is required")]
    MissingDatabaseUrl,
    #[error("RUSTCHAT_REGISTRATION must be `open` or `closed`")]
    InvalidRegistration,
    #[error("RUSTCHAT_ADMIN_USER_IDS must be a comma-separated list of UUIDs")]
    InvalidAdminUserIds,
    #[error(
        "RUSTCHAT_ALLOWED_ORIGINS is required (comma-separated, e.g. https://chat.example.com)"
    )]
    MissingAllowedOrigins,
    #[error("RUSTCHAT_ALLOWED_ORIGINS entries must look like https://host[:port] with no path")]
    InvalidAllowedOrigin,
    #[error("RUSTCHAT_COOKIE_SECURE must be `true` or `false`")]
    InvalidCookieSecure,
    #[error("RUSTCHAT_DB_MAX_CONNECTIONS must be a positive integer")]
    InvalidDbMaxConnections,
    #[error("RUSTCHAT_TRUSTED_PROXY_HOPS must be a non-negative integer")]
    InvalidTrustedProxyHops,
    #[error("RUSTCHAT_GROUP_MEMBER_LIMIT must be between 2 and 500")]
    InvalidGroupMemberLimit,
    #[error("RUSTCHAT_SESSION_IDLE_TIMEOUT_DAYS must be between 1 and 30")]
    InvalidSessionIdleTimeout,
    #[error("authentication rate limits must be between 1 and 100000")]
    InvalidRateLimit,
    #[error(
        "RUSTCHAT_MFA_ENCRYPTION_KEY must be 64 hexadecimal characters (32 random bytes, for example from `openssl rand -hex 32`)"
    )]
    InvalidMfaKey,
    #[error("RUSTCHAT_MFA_ISSUER must be 1 to 64 characters and must not contain a colon")]
    InvalidMfaIssuer,
    #[error(
        "SMTP configuration requires RUSTCHAT_SMTP_HOST, RUSTCHAT_EMAIL_FROM, and RUSTCHAT_PUBLIC_URL"
    )]
    IncompleteEmailConfig,
    #[error("RUSTCHAT_SMTP_PORT must be a valid port number")]
    InvalidSmtpPort,
    #[error("RUSTCHAT_SMTP_USERNAME and RUSTCHAT_SMTP_PASSWORD must be configured together")]
    IncompleteSmtpCredentials,
    #[error(
        "S3-compatible storage configuration requires endpoint, bucket, access key, secret key, and region"
    )]
    IncompleteObjectStorageConfig,
    #[error("RUSTCHAT_S3_ENDPOINT must be an http(s) URL without a path")]
    InvalidObjectStorageEndpoint,
    #[error("RUSTCHAT_ATTACHMENT_MAX_MIB must be between 1 and 100")]
    InvalidAttachmentMax,
    #[error("RUSTCHAT_ATTACHMENT_QUOTA_GIB must be between 1 and 100000")]
    InvalidAttachmentQuota,
    #[error(
        "RUSTCHAT_CLAMAV_ADDR must be host:port, RUSTCHAT_CLAMAV_TIMEOUT_SECS must be 1-600, and scanning requires object storage"
    )]
    InvalidMalwareScanner,
    #[error("Web Push VAPID public key, private key PEM, and subject must be configured together")]
    IncompleteWebPushConfig,
    #[error("Web Push VAPID key or subject is invalid")]
    InvalidWebPushConfig,
    #[error("LiveKit URL, API key, and API secret must be configured together")]
    IncompleteLiveKitConfig,
    #[error("RUSTCHAT_LIVEKIT_URL must be a ws(s) URL without a path")]
    InvalidLiveKitUrl,
    #[error("RUSTCHAT_VIDEO_ENABLED must be `true` or `false`")]
    InvalidVideoEnabled,
    #[error("RUSTCHAT_VIDEO_MAX_STREAMS must be a whole number from 1 to 50")]
    InvalidVideoLimit,
    #[error("RUSTCHAT_LIVEKIT_API_URL must be an `http://` or `https://` address without a path")]
    InvalidLiveKitApiUrl,
}

/// A database URL. It usually embeds a password, so `Debug` is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct DatabaseUrl(pub(super) String);

impl DatabaseUrl {
    pub fn from_lookup(lookup: &impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        lookup("DATABASE_URL")
            .filter(|value| !value.is_empty())
            .map(Self)
            .ok_or(ConfigError::MissingDatabaseUrl)
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&|key| std::env::var(key).ok())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DatabaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DatabaseUrl(<redacted>)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MalwareScannerConfig {
    pub address: String,
    pub timeout: std::time::Duration,
}

#[derive(Clone, PartialEq, Eq)]
pub struct WebPushConfig {
    pub public_key: String,
    pub private_key_pem: String,
    pub subject: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LiveKitConfig {
    pub url: String,
    /// Where this server reaches LiveKit, which may differ from the public `url`.
    pub api_url: String,
    pub api_key: String,
    pub api_secret: String,
}

impl fmt::Debug for LiveKitConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveKitConfig")
            .field("url", &self.url)
            .field("api_key", &"<configured>")
            .field("api_secret", &"<redacted>")
            .finish()
    }
}

impl fmt::Debug for WebPushConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebPushConfig")
            .field("public_key", &"<configured>")
            .field("private_key_pem", &"<redacted>")
            .field("subject", &self.subject)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ObjectStorageConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
}

impl fmt::Debug for ObjectStorageConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectStorageConfig")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .finish()
    }
}

/// The 256-bit key that protects stored TOTP secrets. `Debug` is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct MfaKey(pub(super) [u8; 32]);

impl MfaKey {
    pub fn parse_hex(raw: &str) -> Result<Self, ConfigError> {
        let raw = raw.trim();
        if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ConfigError::InvalidMfaKey);
        }
        let mut key = [0u8; 32];
        for (slot, pair) in key.iter_mut().zip(raw.as_bytes().chunks(2)) {
            let pair = std::str::from_utf8(pair).map_err(|_| ConfigError::InvalidMfaKey)?;
            *slot = u8::from_str_radix(pair, 16).map_err(|_| ConfigError::InvalidMfaKey)?;
        }
        Ok(Self(key))
    }

    pub fn bytes(&self) -> [u8; 32] {
        self.0
    }
}

impl fmt::Debug for MfaKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MfaKey(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MfaConfig {
    pub key: MfaKey,
    /// Shown in authenticator apps next to the account name.
    pub issuer: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct EmailConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
    pub public_url: String,
}

impl fmt::Debug for EmailConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmailConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username.as_ref().map(|_| "<redacted>"))
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("from", &self.from)
            .field("public_url", &self.public_url)
            .finish()
    }
}
