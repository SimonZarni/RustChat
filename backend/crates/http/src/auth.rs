//! Authentication and session endpoints.

mod account;
mod credentials;
mod mfa;
mod profile;
pub use account::*;
pub use credentials::*;
pub use mfa::*;
pub use profile::*;

use axum::{
    Json,
    extract::{FromRequest, FromRequestParts, Path, State},
    http::{StatusCode, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use rustchat_application::{
    auth::{AuthContext, LoginOutcome, LoginResult},
    error::AppError,
    ratelimit::ApiOperation,
};
use rustchat_domain::identity::{
    ProfilePrivacy, ProfileVisibility, Session, SessionId, User, UserProfile,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{ApiError, AppState, client_ip::ClientIp};

/// JSON body extractor whose failures use the structured error format.
#[derive(FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct ApiJson<T>(pub T);

/// The authenticated principal, resolved from the session cookie.
pub struct AuthUser(pub AuthContext);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let authenticated = match jar.get(state.config.cookie_name()) {
            Some(cookie) => {
                let token = cookie.value().to_owned();
                state.auth.authenticate_request(&token).await
            }
            None => Err(AppError::Unauthenticated),
        };
        let request = match authenticated {
            Ok(request) => request,
            Err(AppError::Unauthenticated) => {
                // Requests that fail authentication spend a per-network budget, so a flood
                // of them is cut off instead of being answered indefinitely.
                if let Some(limits) = &state.api_limits {
                    let ClientIp(ip) = ClientIp::from_request_parts(parts, state).await?;
                    limits.enforce_unauthenticated(ip).await?;
                }
                return Err(AppError::Unauthenticated.into());
            }
            Err(other) => return Err(other.into()),
        };
        if let Some(limits) = &state.api_limits {
            let route = parts
                .extensions
                .get::<axum::extract::MatchedPath>()
                .map_or("", |path| path.as_str());
            limits
                .enforce_user(request.context.user.id, classify(&parts.method, route))
                .await?;
        }
        if let (Some(rotated), Some(slot)) = (
            request.rotated_token,
            parts.extensions.get::<RotationSlot>(),
        ) {
            slot.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(rotated);
        }
        Ok(Self(request.context))
    }
}

/// Maps a request to its rate-limit class from the HTTP method and the matched
/// route pattern (never the raw path, which contains identifiers).
fn classify(method: &axum::http::Method, route: &str) -> ApiOperation {
    use axum::http::Method;
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return ApiOperation::Read;
    }
    if *method == Method::POST {
        if route.ends_with("/messages") || route.ends_with("/posts") {
            return ApiOperation::SendMessage;
        }
        const CREATES: [&str; 7] = [
            "/conversations",
            "/communities",
            "/channels",
            "/categories",
            "/roles",
            "/invites",
            "/voice-calls",
        ];
        if CREATES.iter().any(|suffix| route.ends_with(suffix)) {
            return ApiOperation::Create;
        }
    }
    ApiOperation::Write
}

/// Carries a rotated session token from the extractor to the response layer.
#[derive(Clone, Default)]
pub struct RotationSlot(std::sync::Arc<std::sync::Mutex<Option<String>>>);

/// Sets the replacement session cookie when the request's session token was
/// rotated, unless the handler already set or cleared the session cookie
/// itself (login, logout, account closure).
pub async fn apply_session_rotation(
    State(state): State<AppState>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let slot = RotationSlot::default();
    request.extensions_mut().insert(slot.clone());
    let mut response = next.run(request).await;
    let rotated = slot.0.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(token) = rotated {
        let prefix = format!("{}=", state.config.cookie_name());
        let handler_set_cookie = response
            .headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .any(|value| value.to_str().is_ok_and(|v| v.starts_with(&prefix)));
        if !handler_set_cookie && let Ok(value) = session_cookie(&state, token).to_string().parse()
        {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, value);
        }
    }
    response
}

#[derive(Serialize)]
pub struct UserDto {
    id: Uuid,
    username: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

impl From<&User> for UserDto {
    fn from(user: &User) -> Self {
        Self {
            id: user.id.as_uuid(),
            username: user.username.to_string(),
            created_at: user.created_at,
        }
    }
}

#[derive(Serialize)]
pub struct UserEnvelope {
    user: UserDto,
}

#[derive(Serialize)]
pub struct SessionDto {
    id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
    current: bool,
}

#[derive(Serialize)]
pub struct SessionsEnvelope {
    sessions: Vec<SessionDto>,
}

impl From<PrivacyChoice> for ProfileVisibility {
    fn from(value: PrivacyChoice) -> Self {
        match value {
            PrivacyChoice::Everyone => Self::Everyone,
            PrivacyChoice::ConversationMembers => Self::ConversationMembers,
        }
    }
}

fn session_cookie(state: &AppState, value: String) -> Cookie<'static> {
    Cookie::build((state.config.cookie_name(), value))
        .path("/")
        .http_only(true)
        .secure(state.config.cookie_secure)
        .same_site(SameSite::Strict)
        .max_age(state.config.session_ttl)
        .build()
}

fn removal_cookie(state: &AppState) -> Cookie<'static> {
    Cookie::build((state.config.cookie_name(), ""))
        .path("/")
        .http_only(true)
        .secure(state.config.cookie_secure)
        .same_site(SameSite::Strict)
        .max_age(time::Duration::ZERO)
        .build()
}

pub async fn me(AuthUser(auth): AuthUser) -> Json<UserEnvelope> {
    Json(UserEnvelope {
        user: UserDto::from(&auth.user),
    })
}

pub async fn list_sessions(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<SessionsEnvelope>, ApiError> {
    let sessions = state
        .auth
        .list_sessions(&auth)
        .await?
        .into_iter()
        .map(|info| {
            let Session {
                id,
                created_at,
                expires_at,
                ..
            } = info.session;
            SessionDto {
                id: id.as_uuid(),
                created_at,
                expires_at,
                current: info.is_current,
            }
        })
        .collect();
    Ok(Json(SessionsEnvelope { sessions }))
}

pub async fn revoke_session(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path(session_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // An unparseable id cannot name any session: same answer as "not found".
    let id = Uuid::parse_str(&session_id).map_err(|_| AppError::NotFound)?;
    state
        .auth
        .revoke_session(&auth, SessionId::from_uuid(id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
