//! Session-authenticated WebSocket delivery and privacy-scoped presence.

mod envelopes;
mod socket;
use envelopes::*;
use socket::*;

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use axum::{
    extract::{
        State,
        ws::{CloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, header},
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use rustchat_domain::{
    identity::{ConversationId, UserId},
    message::Message as DomainMessage,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ApiError, AppState, auth::AuthUser};

const MAX_CONTROL_BYTES: usize = 16 * 1024;
const MAX_SUBSCRIPTIONS: usize = 100;
const SESSION_REVALIDATE_EVERY: Duration = Duration::from_secs(30);
const HEARTBEAT_EVERY: Duration = Duration::from_secs(25);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(75);

pub async fn upgrade(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: axum_extra::extract::cookie::CookieJar,
    AuthUser(auth): AuthUser,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    if !origin_allowed(&headers, &state.config.allowed_origins) {
        return Err(ApiError::OriginNotAllowed);
    }
    let token = jar
        .get(state.config.cookie_name())
        .map(|cookie| cookie.value().to_owned())
        .ok_or(rustchat_application::error::AppError::Unauthenticated)?;
    let user_id = auth.user.id;
    Ok(ws
        .max_message_size(MAX_CONTROL_BYTES)
        .max_frame_size(MAX_CONTROL_BYTES)
        .on_upgrade(move |socket| run_socket(socket, state, user_id, token)))
}

fn origin_allowed(headers: &HeaderMap, allowed: &[String]) -> bool {
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| allowed.iter().any(|entry| entry == origin))
}

#[cfg(test)]
mod tests;
