//! Determining the client network for rate limiting.
//!
//! The TCP peer address is authoritative unless the operator states that the
//! server sits behind a known number of trusted reverse proxies. Forwarding
//! headers are otherwise ignored, so a client cannot choose its own identity.

use std::{
    net::{IpAddr, SocketAddr},
    num::NonZeroUsize,
};

use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::{header::HeaderName, request::Parts},
};
use rustchat_application::error::AppError;

use crate::{ApiError, AppState};

const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientIpSource {
    /// Use the TCP peer address. Correct when clients connect directly.
    Peer,
    /// Take the address from `X-Forwarded-For`, counting `trusted_hops`
    /// entries from the right. Each trusted proxy appends the address it saw,
    /// so with one proxy the last entry is the client. Only safe when every
    /// request reaches the server through those proxies.
    ForwardedFor { trusted_hops: NonZeroUsize },
}

/// Pure resolution logic. Falls back to the peer address if the header is
/// absent, too short or unparsable; behind a proxy that lumps clients
/// together, which fails safe (stricter) rather than letting a client pick.
pub fn resolve(source: ClientIpSource, forwarded_for: &[&str], peer: IpAddr) -> IpAddr {
    match source {
        ClientIpSource::Peer => peer,
        ClientIpSource::ForwardedFor { trusted_hops } => {
            let entries: Vec<&str> = forwarded_for
                .iter()
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .collect();
            entries
                .len()
                .checked_sub(trusted_hops.get())
                .and_then(|index| entries.get(index))
                .and_then(|entry| entry.parse::<IpAddr>().ok())
                .unwrap_or(peer)
        }
    }
}

/// The resolved client address of the current request.
pub struct ClientIp(pub IpAddr);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip())
            // Missing connection info is a server wiring error, never a
            // reason to skip rate limiting.
            .ok_or_else(|| AppError::internal("connection info missing from request"))?;
        let forwarded: Vec<&str> = parts
            .headers
            .get_all(X_FORWARDED_FOR)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        Ok(Self(resolve(state.config.client_ip, &forwarded, peer)))
    }
}

#[cfg(test)]
mod tests;
