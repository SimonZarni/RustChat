//! Network, database and browser-facing settings.

use super::*;

/// Address the server listens on.
pub(super) fn bind_addr(lookup: Lookup<'_>) -> Result<SocketAddr, ConfigError> {
    lookup("RUSTCHAT_BIND")
        .unwrap_or_else(|| DEFAULT_BIND.to_owned())
        .parse()
        .map_err(|_| ConfigError::InvalidBindAddr)
}

/// Size of the database pool.
pub(super) fn db_max_connections(lookup: Lookup<'_>) -> Result<u32, ConfigError> {
    Ok(match lookup("RUSTCHAT_DB_MAX_CONNECTIONS") {
        None => DEFAULT_DB_MAX_CONNECTIONS,
        Some(raw) => raw
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or(ConfigError::InvalidDbMaxConnections)?,
    })
}

/// Origins browsers may call from; at least one is required.
pub(super) fn allowed_origins(lookup: Lookup<'_>) -> Result<Vec<String>, ConfigError> {
    let allowed_origins: Vec<String> = lookup("RUSTCHAT_ALLOWED_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(str::to_owned)
        .collect();
    if allowed_origins.is_empty() {
        return Err(ConfigError::MissingAllowedOrigins);
    }
    if !allowed_origins.iter().all(|o| is_valid_origin(o)) {
        return Err(ConfigError::InvalidAllowedOrigin);
    }
    Ok(allowed_origins)
}

/// Whether cookies require HTTPS.
pub(super) fn cookie_secure(lookup: Lookup<'_>) -> Result<bool, ConfigError> {
    // Secure by default; `false` is for plain-HTTP local development only.
    Ok(match lookup("RUSTCHAT_COOKIE_SECURE").as_deref() {
        None | Some("true") => true,
        Some("false") => false,
        Some(_) => return Err(ConfigError::InvalidCookieSecure),
    })
}

/// Where the client's address is read from.
pub(super) fn client_ip(lookup: Lookup<'_>) -> Result<ClientIpSource, ConfigError> {
    // 0 (default): use the TCP peer address. N > 0: the server is only
    // reachable through N trusted reverse proxies; use X-Forwarded-For.
    Ok(match lookup("RUSTCHAT_TRUSTED_PROXY_HOPS") {
        None => ClientIpSource::Peer,
        Some(raw) => {
            let hops: usize = raw
                .parse()
                .map_err(|_| ConfigError::InvalidTrustedProxyHops)?;
            NonZeroUsize::new(hops).map_or(ClientIpSource::Peer, |trusted_hops| {
                ClientIpSource::ForwardedFor { trusted_hops }
            })
        }
    })
}

fn is_valid_origin(origin: &str) -> bool {
    let Some(host) = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
    else {
        return false;
    };
    !host.is_empty() && !host.contains(['/', '?', '#', ' ', '@'])
}
