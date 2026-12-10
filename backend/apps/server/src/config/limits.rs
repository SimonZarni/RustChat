//! Authentication and API rate limits.

use super::*;

/// Budgets for sign-in and registration.
pub(super) fn rate_limits(lookup: Lookup<'_>) -> Result<RateLimitConfig, ConfigError> {
    let default_rate_limits = RateLimitConfig::default();
    Ok(RateLimitConfig {
        login_per_ip: RateLimitRule {
            max: rate_limit(
                lookup,
                "RUSTCHAT_LOGIN_PER_IP_LIMIT",
                default_rate_limits.login_per_ip.max,
            )?,
            window: default_rate_limits.login_per_ip.window,
        },
        login_failures_per_user: RateLimitRule {
            max: rate_limit(
                lookup,
                "RUSTCHAT_LOGIN_PER_USERNAME_LIMIT",
                default_rate_limits.login_failures_per_user.max,
            )?,
            window: default_rate_limits.login_failures_per_user.window,
        },
        register_per_ip: RateLimitRule {
            max: rate_limit(
                lookup,
                "RUSTCHAT_REGISTER_PER_IP_LIMIT",
                default_rate_limits.register_per_ip.max,
            )?,
            window: default_rate_limits.register_per_ip.window,
        },
    })
}

/// Per-user budgets for general API traffic.
pub(super) fn api_rate_limits(lookup: Lookup<'_>) -> Result<ApiRateLimitConfig, ConfigError> {
    let default_api = ApiRateLimitConfig::default();
    let api_rule = |key: &str, default: RateLimitRule| -> Result<RateLimitRule, ConfigError> {
        Ok(RateLimitRule {
            max: rate_limit(lookup, key, default.max)?,
            window: default.window,
        })
    };
    Ok(ApiRateLimitConfig {
        reads_per_user: api_rule("RUSTCHAT_API_READ_LIMIT", default_api.reads_per_user)?,
        writes_per_user: api_rule("RUSTCHAT_API_WRITE_LIMIT", default_api.writes_per_user)?,
        messages_per_user: api_rule("RUSTCHAT_MESSAGE_SEND_LIMIT", default_api.messages_per_user)?,
        creations_per_user: api_rule("RUSTCHAT_CREATE_LIMIT", default_api.creations_per_user)?,
        unauthenticated_per_ip: api_rule(
            "RUSTCHAT_UNAUTHENTICATED_LIMIT",
            default_api.unauthenticated_per_ip,
        )?,
    })
}

fn rate_limit(lookup: Lookup<'_>, key: &str, default: u32) -> Result<u32, ConfigError> {
    match lookup(key) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|limit| (1..=MAX_RATE_LIMIT).contains(limit))
            .ok_or(ConfigError::InvalidRateLimit),
    }
}
