//! Shared setup for the auth API tests: app construction, requests and helpers.

use std::{collections::HashSet, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use rustchat_application::{
    auth::{AuthConfig, AuthService, RegistrationPolicy},
    communities::{CommunityService, CommunityServiceConfig},
    conversations::{ConversationConfig, ConversationService},
    error::AppError,
    messages::{MessageConfig, MessageService},
    ports::{EmailDelivery, RateLimitRule},
    ratelimit::RateLimitConfig,
};
use rustchat_domain::identity::UserId;
use rustchat_http::{AppEvents, AppState, ClientIpSource, HttpConfig, router};
use rustchat_infrastructure::{
    postgres::{
        PgCommunityRepository, PgConversationRepository, PgMessageRepository, PgSessionRepository,
        PgUserRepository,
    },
    ratelimit::InMemoryRateLimiter,
    security::{Argon2Hasher, OsTokenService, SystemClock},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message as TungsteniteMessage, client::IntoClientRequest},
};
use tower::ServiceExt;
pub(crate) const ORIGIN: &str = "https://chat.example.test";

pub(crate) const PASSWORD: &str = "correct horse battery";

pub(crate) const COOKIE_NAME: &str = "__Host-rustchat_session";

pub(crate) const PEER: &str = "203.0.113.50:40000";

/// Limits high enough that these tests, which are not about rate limiting,
/// never reach them. Rate limiting is covered in `rate_limit_api.rs`.
pub(crate) fn generous_limits() -> RateLimitConfig {
    let rule = RateLimitRule {
        max: 10_000,
        window: time::Duration::hours(1),
    };
    RateLimitConfig {
        login_per_ip: rule,
        login_failures_per_user: rule,
        register_per_ip: rule,
    }
}

pub(crate) fn app_with(pool: PgPool, registration: RegistrationPolicy) -> Router {
    app_with_member_limit(pool, registration, 100)
}

pub(crate) fn app_with_member_limit(
    pool: PgPool,
    registration: RegistrationPolicy,
    max_members: usize,
) -> Router {
    app_with_member_limit_and_email(pool, registration, max_members, None)
}

pub(crate) fn app_with_email(pool: PgPool, delivery: Arc<dyn EmailDelivery>) -> Router {
    app_with_member_limit_and_email(pool, RegistrationPolicy::Open, 100, Some(delivery))
}

pub(crate) fn app_with_member_limit_and_email(
    pool: PgPool,
    registration: RegistrationPolicy,
    max_members: usize,
    email_delivery: Option<Arc<dyn EmailDelivery>>,
) -> Router {
    let ready_pool = pool.clone();
    app_with_readiness_probe(
        pool,
        registration,
        max_members,
        email_delivery,
        None,
        HashSet::new(),
        move || {
            let pool = ready_pool.clone();
            async move { rustchat_infrastructure::postgres::ready(&pool).await }
        },
    )
}

pub(crate) fn app_with_readiness_probe<F, Fut>(
    pool: PgPool,
    registration: RegistrationPolicy,
    max_members: usize,
    email_delivery: Option<Arc<dyn EmailDelivery>>,
    events: Option<AppEvents>,
    admin_user_ids: HashSet<UserId>,
    readiness_probe: F,
) -> Router
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = bool> + Send + 'static,
{
    let session_ttl = time::Duration::days(30);
    let mut auth = AuthService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgSessionRepository::new(pool.clone())),
        // Low Argon2 costs keep the suite fast; the algorithm is unchanged.
        Arc::new(Argon2Hasher::with_costs(8, 1, 1).unwrap()),
        Arc::new(OsTokenService),
        Arc::new(SystemClock),
        Arc::new(InMemoryRateLimiter::new()),
        AuthConfig {
            registration,
            session_ttl,
            rate_limits: generous_limits(),
        },
    )
    .with_instance_admins(admin_user_ids);
    if let Some(delivery) = email_delivery {
        auth = auth.with_email_delivery(delivery, ORIGIN.to_owned());
    }
    let conversations = ConversationService::new(
        Arc::new(PgUserRepository::new(pool.clone())),
        Arc::new(PgConversationRepository::new(pool.clone())),
        ConversationConfig {
            max_members,
            max_page_size: 100,
        },
    );
    let messages = MessageService::new(
        Arc::new(PgMessageRepository::new(pool.clone())),
        MessageConfig { max_page_size: 100 },
    );
    let communities = CommunityService::new(
        Arc::new(PgCommunityRepository::new(pool.clone())),
        Arc::new(OsTokenService),
        Arc::new(SystemClock),
        CommunityServiceConfig {
            max_invite_ttl: time::Duration::days(30),
        },
    );
    let events = events.unwrap_or_else(|| AppEvents {
        messages: tokio::sync::broadcast::channel(256).0,
        typing: tokio::sync::broadcast::channel(256).0,
        read_cursors: tokio::sync::broadcast::channel(256).0,
        reactions: tokio::sync::broadcast::channel(256).0,
        pins: tokio::sync::broadcast::channel(256).0,
        delivery_cursors: tokio::sync::broadcast::channel(256).0,
        presence: tokio::sync::broadcast::channel(256).0,
        community: tokio::sync::broadcast::channel(256).0,
    });
    router(
        AppState::new(
            Arc::new(auth),
            Arc::new(conversations),
            Arc::new(messages),
            Arc::new(communities),
            events,
            HttpConfig {
                allowed_origins: vec![ORIGIN.to_owned()],
                cookie_secure: true,
                session_ttl,
                client_ip: ClientIpSource::Peer,
            },
        )
        .with_readiness_probe(readiness_probe),
    )
}

pub(crate) fn app(pool: PgPool) -> Router {
    app_with(pool, RegistrationPolicy::Open)
}

pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) json: Value,
}

#[derive(Clone, Default)]
pub(crate) struct CapturedEmail(pub(crate) Arc<tokio::sync::Mutex<Vec<String>>>);

#[async_trait::async_trait]
impl EmailDelivery for CapturedEmail {
    async fn send(
        &self,
        _recipient: &rustchat_domain::identity::EmailAddress,
        _subject: &str,
        text: &str,
    ) -> Result<(), AppError> {
        self.0.lock().await.push(text.to_owned());
        Ok(())
    }
}

pub(crate) async fn latest_email_token(delivery: &CapturedEmail) -> String {
    let messages = delivery.0.lock().await;
    let body = messages.last().expect("email delivery captured");
    body.split("token=")
        .nth(1)
        .and_then(|value| value.split_whitespace().next())
        .expect("token in email link")
        .to_owned()
}

impl Reply {
    pub(crate) fn error_code(&self) -> &str {
        self.json["error"]["code"].as_str().unwrap_or("<none>")
    }

    /// The `name=value` pair of the session cookie, if one was set.
    pub(crate) fn session_cookie(&self) -> Option<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with(COOKIE_NAME))
            .and_then(|v| v.split(';').next())
            .map(str::to_owned)
    }

    pub(crate) fn set_cookie_header(&self) -> String {
        self.headers
            .get(header::SET_COOKIE)
            .expect("Set-Cookie header")
            .to_str()
            .unwrap()
            .to_owned()
    }
}

pub(crate) struct Call<'a> {
    pub(crate) method: Method,
    pub(crate) uri: &'a str,
    pub(crate) body: Option<Value>,
    pub(crate) cookie: Option<&'a str>,
    pub(crate) origin: Option<&'a str>,
}

pub(crate) fn add_reaction_call<'a>(uri: &'a str, cookie: &'a str) -> Call<'a> {
    Call {
        method: Method::PUT,
        uri,
        body: Some(json!({"emoji":"👍"})),
        cookie: Some(cookie),
        origin: Some(ORIGIN),
    }
}

pub(crate) async fn send(app: &Router, call: Call<'_>) -> Reply {
    let mut builder = Request::builder().method(call.method).uri(call.uri);
    if let Some(cookie) = call.cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if let Some(origin) = call.origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    let body = match call.body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(PEER.parse::<SocketAddr>().unwrap()));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        json,
    }
}

pub(crate) async fn connect_websocket(
    url: &str,
    cookie: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert(header::COOKIE, cookie.parse().unwrap());
    request
        .headers_mut()
        .insert(header::ORIGIN, ORIGIN.parse().unwrap());
    connect_async(request).await.unwrap().0
}

pub(crate) async fn next_websocket_json<S>(socket: &mut S) -> Value
where
    S: futures_util::Stream<
            Item = Result<TungsteniteMessage, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(Ok(TungsteniteMessage::Text(text))) = socket.next().await {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
    })
    .await
    .expect("websocket event timed out")
}

pub(crate) async fn post_json(app: &Router, uri: &str, body: Value) -> Reply {
    send(
        app,
        Call {
            method: Method::POST,
            uri,
            body: Some(body),
            cookie: None,
            origin: Some(ORIGIN),
        },
    )
    .await
}

pub(crate) async fn get(app: &Router, uri: &str, cookie: Option<&str>) -> Reply {
    send(
        app,
        Call {
            method: Method::GET,
            uri,
            body: None,
            cookie,
            origin: None,
        },
    )
    .await
}

pub(crate) async fn authed(app: &Router, method: Method, uri: &str, cookie: &str) -> Reply {
    send(
        app,
        Call {
            method,
            uri,
            body: None,
            cookie: Some(cookie),
            origin: Some(ORIGIN),
        },
    )
    .await
}

pub(crate) async fn register(app: &Router, username: &str) -> Reply {
    post_json(
        app,
        "/api/v1/auth/register",
        json!({"username": username, "password": PASSWORD}),
    )
    .await
}

/// Register (if needed) and log in; returns the session cookie pair.
pub(crate) async fn login_cookie(app: &Router, username: &str) -> String {
    let reply = post_json(
        app,
        "/api/v1/auth/login",
        json!({"username": username, "password": PASSWORD}),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "login failed: {:?}",
        reply.json
    );
    reply.session_cookie().expect("session cookie")
}

pub(crate) async fn send_raw(app: &Router, uri: &str, body: &str, content_type: &str) -> Reply {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body.to_owned()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(PEER.parse::<SocketAddr>().unwrap()));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}
