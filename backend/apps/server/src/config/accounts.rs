//! Registration, administrators, sessions, groups and two-step verification.

use super::*;

/// Whether new accounts may be created.
pub(super) fn registration(lookup: Lookup<'_>) -> Result<RegistrationPolicy, ConfigError> {
    Ok(match lookup("RUSTCHAT_REGISTRATION").as_deref() {
        None | Some("open") => RegistrationPolicy::Open,
        Some("closed") => RegistrationPolicy::Closed,
        Some(_) => return Err(ConfigError::InvalidRegistration),
    })
}

/// Accounts with instance administrator rights.
pub(super) fn admin_user_ids(lookup: Lookup<'_>) -> Result<HashSet<UserId>, ConfigError> {
    let admin_user_ids = lookup("RUSTCHAT_ADMIN_USER_IDS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            Uuid::parse_str(value)
                .map(UserId::from_uuid)
                .map_err(|_| ConfigError::InvalidAdminUserIds)
        })
        .collect::<Result<HashSet<_>, _>>()?;
    Ok(admin_user_ids)
}

/// Most members a group conversation may have.
pub(super) fn group_member_limit(lookup: Lookup<'_>) -> Result<usize, ConfigError> {
    Ok(match lookup("RUSTCHAT_GROUP_MEMBER_LIMIT") {
        None => DEFAULT_GROUP_MEMBER_LIMIT,
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|n| (2..=MAX_GROUP_MEMBER_LIMIT).contains(n))
            .ok_or(ConfigError::InvalidGroupMemberLimit)?,
    })
}

/// Inactivity after which a session ends.
pub(super) fn session_idle_timeout(lookup: Lookup<'_>) -> Result<time::Duration, ConfigError> {
    Ok(match lookup("RUSTCHAT_SESSION_IDLE_TIMEOUT_DAYS") {
        None => time::Duration::days(DEFAULT_SESSION_IDLE_DAYS),
        Some(raw) => time::Duration::days(
            raw.parse::<i64>()
                .ok()
                .filter(|n| (1..=MAX_SESSION_IDLE_DAYS).contains(n))
                .ok_or(ConfigError::InvalidSessionIdleTimeout)?,
        ),
    })
}

/// Present when an encryption key is configured.
pub(super) fn mfa(lookup: Lookup<'_>) -> Result<Option<MfaConfig>, ConfigError> {
    Ok(
        match lookup("RUSTCHAT_MFA_ENCRYPTION_KEY").filter(|v| !v.trim().is_empty()) {
            None => None,
            Some(raw) => {
                let issuer = lookup("RUSTCHAT_MFA_ISSUER")
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "RustChat".to_owned());
                if issuer.chars().count() > 64 || issuer.contains(':') {
                    return Err(ConfigError::InvalidMfaIssuer);
                }
                Some(MfaConfig {
                    key: MfaKey::parse_hex(&raw)?,
                    issuer,
                })
            }
        },
    )
}
