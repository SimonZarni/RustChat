//! Several server instances sharing one PostgreSQL database: events, outbox
//! dispatch and presence must behave as if there were a single server.
//! Requires `DATABASE_URL` (see README "Local services").

mod bus;
mod presence;

#[path = "../common/mod.rs"]
mod common;

use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Router, http::Method};
use common::{Options, app, call, node, register, sign_in_existing};
use futures_util::{SinkExt, StreamExt};
use rustchat_application::ports::{EventBus, OutboxRepository};
use rustchat_infrastructure::{MIGRATOR, cluster::PgEventBus, postgres::PgOutboxRepository};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message as Frame, client::IntoClientRequest},
};
use uuid::Uuid;

/// Each test opens listener connections beside its pool, so running them all at once can
/// exhaust a default PostgreSQL (100 connections). They run one at a time instead.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Serve a router on a free port and return its realtime WebSocket URL.
async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("ws://{address}/api/v1/realtime")
}

async fn connect(url: &str, cookie: &str) -> Socket {
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    request
        .headers_mut()
        .insert("origin", common::ORIGIN.parse().unwrap());
    connect_async(request).await.unwrap().0
}

/// The next JSON frame matching `wanted`, ignoring others, or a panic after five seconds.
async fn next_matching(socket: &mut Socket, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match socket.next().await {
                Some(Ok(Frame::Text(text))) => {
                    let value: Value = serde_json::from_str(text.as_str()).unwrap();
                    if wanted(&value) {
                        return value;
                    }
                }
                Some(Ok(_)) => {}
                other => panic!("socket ended while waiting for {what}: {other:?}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// True when no JSON frame matching `unwanted` arrives within `window`.
async fn stays_quiet(
    socket: &mut Socket,
    window: Duration,
    unwanted: impl Fn(&Value) -> bool,
) -> bool {
    let deadline = tokio::time::Instant::now() + window;
    loop {
        match tokio::time::timeout_at(deadline, socket.next()).await {
            Err(_) => return true,
            Ok(Some(Ok(Frame::Text(text)))) => {
                if unwanted(&serde_json::from_str(text.as_str()).unwrap()) {
                    return false;
                }
            }
            Ok(Some(Ok(_))) => {}
            Ok(_) => return true,
        }
    }
}

async fn subscribe(socket: &mut Socket, conversation: &str) {
    socket
        .send(Frame::Text(
            json!({"type": "subscribe", "conversation_id": conversation})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    next_matching(socket, "subscribed", |v| v["type"] == "subscribed").await;
}

struct Fixture {
    node_a: common::Node,
    node_b: common::Node,
    url_a: String,
    url_b: String,
    alice: String,
    bobby: String,
    conversation: String,
}

/// Two instances, alice and bobby in a direct conversation, each signed in.
async fn fixture(pool: PgPool) -> Fixture {
    let cluster = |id| Options {
        cluster: Some(id),
        ..Options::default()
    };
    let node_a = node(pool.clone(), cluster(Uuid::now_v7()));
    let node_b = node(pool, cluster(Uuid::now_v7()));
    register(&node_a.router, "alice").await;
    register(&node_a.router, "bobby").await;
    let alice = sign_in_existing(&node_a.router, "alice").await;
    let bobby = sign_in_existing(&node_a.router, "bobby").await;
    let created = call(
        &node_a.router,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type": "direct", "username": "bobby"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let url_a = serve(node_a.router.clone()).await;
    let url_b = serve(node_b.router.clone()).await;
    Fixture {
        node_a,
        node_b,
        url_a,
        url_b,
        alice,
        bobby,
        conversation,
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn pin_changes_reach_other_instances_without_message_content(pool: PgPool) {
    let _guard = ONE_AT_A_TIME.lock().await;
    let fixture = fixture(pool).await;
    let mut socket = connect(&fixture.url_b, &fixture.bobby).await;
    subscribe(&mut socket, &fixture.conversation).await;
    let messages = format!("/api/v1/conversations/{}/messages", fixture.conversation);
    let message = call(
        &fixture.node_a.router,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"private pinned content"})),
        Some(&fixture.alice),
    )
    .await;
    let id = message.json["message"]["id"].as_str().unwrap();
    let pin = format!("{messages}/{id}/pin");
    let response = call(
        &fixture.node_a.router,
        Method::PUT,
        &pin,
        None,
        Some(&fixture.alice),
    )
    .await;
    assert_eq!(response.status, axum::http::StatusCode::NO_CONTENT);
    let event = next_matching(&mut socket, "pin update", |v| v["type"] == "pins.updated").await;
    assert_eq!(event["conversation_id"], fixture.conversation);
    assert!(!event.to_string().contains("private pinned content"));
    assert_eq!(
        call(
            &fixture.node_a.router,
            Method::DELETE,
            &pin,
            None,
            Some(&fixture.alice)
        )
        .await
        .status,
        axum::http::StatusCode::NO_CONTENT
    );
    next_matching(&mut socket, "unpin update", |v| v["type"] == "pins.updated").await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_message_sent_on_one_instance_reaches_a_client_on_another_exactly_once(pool: PgPool) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let f = fixture(pool).await;
    let mut bobby = connect(&f.url_b, &f.bobby).await;
    subscribe(&mut bobby, &f.conversation).await;

    let sent = call(
        &f.node_a.router,
        Method::POST,
        &format!("/api/v1/conversations/{}/messages", f.conversation),
        Some(json!({"client_message_id": Uuid::now_v7(), "content": "across instances"})),
        Some(&f.alice),
    )
    .await;
    assert_eq!(
        sent.status,
        axum::http::StatusCode::CREATED,
        "{:?}",
        sent.json
    );

    let event = next_matching(&mut bobby, "message.created", |v| {
        v["type"] == "message.created"
    })
    .await;
    assert_eq!(event["payload"]["content"], "across instances");
    // Two instances run dispatchers, but only the one that claimed the row delivers it.
    assert!(
        stays_quiet(&mut bobby, Duration::from_millis(1500), |v| v["type"]
            == "message.created")
        .await,
        "the message must not be delivered twice"
    );

    // Edits made on one instance reach a client on the other too.
    let message_id = sent.json["message"]["id"].as_str().unwrap();
    let edited = call(
        &f.node_a.router,
        Method::PATCH,
        &format!(
            "/api/v1/conversations/{}/messages/{message_id}",
            f.conversation
        ),
        Some(json!({"content": "edited"})),
        Some(&f.alice),
    )
    .await;
    assert_eq!(
        edited.status,
        axum::http::StatusCode::OK,
        "{:?}",
        edited.json
    );
    let update = next_matching(&mut bobby, "message.updated", |v| {
        v["type"] == "message.updated"
    })
    .await;
    assert_eq!(update["payload"]["content"], "edited");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn typing_reactions_and_cursors_cross_instances(pool: PgPool) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let f = fixture(pool).await;
    let mut alice = connect(&f.url_a, &f.alice).await;
    let mut bobby = connect(&f.url_b, &f.bobby).await;
    subscribe(&mut alice, &f.conversation).await;
    subscribe(&mut bobby, &f.conversation).await;

    alice
        .send(Frame::Text(
            json!({"type": "typing", "conversation_id": f.conversation, "active": true})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let typing = next_matching(&mut bobby, "typing.started", |v| {
        v["type"] == "typing.started"
    })
    .await;
    assert_eq!(typing["conversation_id"], f.conversation.as_str());

    let sent = call(
        &f.node_a.router,
        Method::POST,
        &format!("/api/v1/conversations/{}/messages", f.conversation),
        Some(json!({"client_message_id": Uuid::now_v7(), "content": "hello"})),
        Some(&f.alice),
    )
    .await;
    let message_id = sent.json["message"]["id"].as_str().unwrap().to_owned();
    let sequence = sent.json["message"]["sequence"].as_i64().unwrap();

    // A reaction made through instance A, a read cursor made through instance B.
    let reacted = call(
        &f.node_a.router,
        Method::PUT,
        &format!(
            "/api/v1/conversations/{}/messages/{message_id}/reactions",
            f.conversation
        ),
        Some(json!({"emoji": "👍"})),
        Some(&f.alice),
    )
    .await;
    assert_eq!(
        reacted.status,
        axum::http::StatusCode::OK,
        "{:?}",
        reacted.json
    );
    next_matching(&mut bobby, "reaction.added", |v| {
        v["type"] == "reaction.added"
    })
    .await;

    let read = call(
        &f.node_b.router,
        Method::PUT,
        &format!("/api/v1/conversations/{}/read-cursor", f.conversation),
        Some(json!({ "sequence": sequence })),
        Some(&f.bobby),
    )
    .await;
    assert_eq!(read.status, axum::http::StatusCode::OK, "{:?}", read.json);
    let cursor = next_matching(&mut alice, "read_cursor.updated", |v| {
        v["type"] == "read_cursor.updated"
    })
    .await;
    assert_eq!(cursor["payload"]["sequence"], sequence);
}
