//! The realtime WebSocket: acknowledgements, reconnects and slow readers.

mod delivery;
mod protocol;

use std::{collections::HashSet, net::SocketAddr, time::Duration};

use axum::http::{Method, StatusCode};
use futures_util::{SinkExt, StreamExt};
use rustchat_application::auth::RegistrationPolicy;
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::{Message, MessageContent},
};
use rustchat_http::{
    AppEvents, CommunityEvent, DeliveryCursorEvent, ReactionEvent, ReadCursorEvent,
};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_tungstenite::tungstenite::Message as TungsteniteMessage;
use uuid::Uuid;

use crate::harness::{
    Call, ORIGIN, app, app_with_readiness_probe, connect_websocket, get, login_cookie,
    next_websocket_json, register, send,
};

#[sqlx::test(migrator = "MIGRATOR")]
async fn websocket_closes_and_allows_reconnect_after_read_cursor_bus_lag(pool: PgPool) {
    let (read_cursor_sender, _) = tokio::sync::broadcast::channel(1);
    let events = AppEvents {
        messages: tokio::sync::broadcast::channel(8).0,
        typing: tokio::sync::broadcast::channel(8).0,
        read_cursors: read_cursor_sender.clone(),
        reactions: tokio::sync::broadcast::channel(8).0,
        pins: tokio::sync::broadcast::channel(256).0,
        delivery_cursors: tokio::sync::broadcast::channel(8).0,
        presence: tokio::sync::broadcast::channel(8).0,
        community: tokio::sync::broadcast::channel(8).0,
    };
    let app = app_with_readiness_probe(
        pool,
        RegistrationPolicy::Open,
        100,
        None,
        Some(events),
        HashSet::new(),
        || async { true },
    );
    register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let created = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"bobby"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let conversation_id = created.json["conversation"]["id"].as_str().unwrap();
    let alice_id = get(&app, "/api/v1/auth/me", Some(&alice)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .parse::<Uuid>()
        .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            server_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let url = format!("ws://{address}/api/v1/realtime");
    let mut socket = connect_websocket(&url, &bobby).await;
    socket
        .send(TungsteniteMessage::Text(
            json!({"type":"subscribe", "conversation_id":conversation_id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(next_websocket_json(&mut socket).await["type"], "subscribed");
    assert_eq!(
        next_websocket_json(&mut socket).await["type"],
        "presence.updated"
    );

    for sequence in 1..=1024 {
        read_cursor_sender
            .send(ReadCursorEvent {
                conversation_id: Uuid::parse_str(conversation_id).unwrap(),
                user_id: alice_id,
                sequence,
                occurred_at: time::OffsetDateTime::now_utc(),
            })
            .unwrap();
    }
    let close = tokio::time::timeout(Duration::from_secs(3), socket.next())
        .await
        .expect("lagged socket should close")
        .expect("websocket stream should yield a frame")
        .expect("websocket frame should be valid");
    let TungsteniteMessage::Close(Some(frame)) = close else {
        panic!("expected a retryable websocket close, received {close:?}");
    };
    assert_eq!(u16::from(frame.code), 1013);

    let mut reconnected = connect_websocket(&url, &bobby).await;
    reconnected
        .send(TungsteniteMessage::Text(
            json!({"type":"subscribe", "conversation_id":conversation_id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(
        next_websocket_json(&mut reconnected).await["type"],
        "subscribed"
    );
    reconnected.close(None).await.unwrap();
    server.abort();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn websocket_closes_and_allows_reconnect_after_community_bus_lag(pool: PgPool) {
    let (community_sender, _) = tokio::sync::broadcast::channel(1);
    let events = AppEvents {
        messages: tokio::sync::broadcast::channel(8).0,
        typing: tokio::sync::broadcast::channel(8).0,
        read_cursors: tokio::sync::broadcast::channel(8).0,
        reactions: tokio::sync::broadcast::channel(8).0,
        pins: tokio::sync::broadcast::channel(256).0,
        delivery_cursors: tokio::sync::broadcast::channel(8).0,
        presence: tokio::sync::broadcast::channel(8).0,
        community: community_sender.clone(),
    };
    let app = app_with_readiness_probe(
        pool,
        RegistrationPolicy::Open,
        100,
        None,
        Some(events),
        HashSet::new(),
        || async { true },
    );
    register(&app, "alice").await;
    let alice = login_cookie(&app, "alice").await;
    let created = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities",
            body: Some(json!({"name":"Lag test", "description":""})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let community_id = Uuid::parse_str(created.json["community"]["id"].as_str().unwrap()).unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            server_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let url = format!("ws://{address}/api/v1/realtime");
    let mut socket = connect_websocket(&url, &alice).await;

    for _ in 0..1024 {
        community_sender
            .send(CommunityEvent {
                community_id,
                kind: "channels.updated",
                occurred_at: time::OffsetDateTime::now_utc(),
            })
            .unwrap();
    }
    let close = tokio::time::timeout(Duration::from_secs(3), socket.next())
        .await
        .expect("lagged community socket should close")
        .expect("websocket stream should yield a frame")
        .expect("websocket frame should be valid");
    let TungsteniteMessage::Close(Some(frame)) = close else {
        panic!("expected a retryable websocket close, received {close:?}");
    };
    assert_eq!(u16::from(frame.code), 1013);

    let mut reconnected = connect_websocket(&url, &alice).await;
    reconnected
        .send(TungsteniteMessage::Ping(vec![1].into()))
        .await
        .unwrap();
    let pong = tokio::time::timeout(Duration::from_secs(3), reconnected.next())
        .await
        .expect("reconnected socket should respond")
        .expect("websocket stream should yield a frame")
        .expect("websocket frame should be valid");
    assert!(matches!(pong, TungsteniteMessage::Pong(payload) if payload.as_ref() == [1]));
    reconnected.close(None).await.unwrap();
    server.abort();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn websocket_closes_and_allows_resubscribe_after_message_bus_lag(pool: PgPool) {
    let (message_sender, _) = tokio::sync::broadcast::channel(1);
    let events = AppEvents {
        messages: message_sender.clone(),
        typing: tokio::sync::broadcast::channel(8).0,
        read_cursors: tokio::sync::broadcast::channel(8).0,
        reactions: tokio::sync::broadcast::channel(8).0,
        pins: tokio::sync::broadcast::channel(256).0,
        delivery_cursors: tokio::sync::broadcast::channel(8).0,
        presence: tokio::sync::broadcast::channel(8).0,
        community: tokio::sync::broadcast::channel(8).0,
    };
    let app = app_with_readiness_probe(
        pool,
        RegistrationPolicy::Open,
        100,
        None,
        Some(events),
        HashSet::new(),
        || async { true },
    );
    register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let created = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"bobby"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let conversation_id =
        Uuid::parse_str(created.json["conversation"]["id"].as_str().unwrap()).unwrap();
    let bobby_id = Uuid::parse_str(
        get(&app, "/api/v1/auth/me", Some(&bobby)).await.json["user"]["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            server_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let url = format!("ws://{address}/api/v1/realtime");
    let mut socket = connect_websocket(&url, &bobby).await;
    let subscribe = json!({"type":"subscribe", "conversation_id":conversation_id});
    socket
        .send(TungsteniteMessage::Text(subscribe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(next_websocket_json(&mut socket).await["type"], "subscribed");

    for sequence in 1..=1024 {
        message_sender
            .send(Message {
                id: MessageId::from_uuid(Uuid::now_v7()),
                conversation_id: ConversationId::from_uuid(conversation_id),
                sender_id: Some(UserId::from_uuid(bobby_id)),
                webhook_name: None,
                sequence,
                client_message_id: Uuid::now_v7(),
                reply_to_message_id: None,
                thread_root_id: None,
                also_in_channel: false,
                thread_reply_count: 0,
                thread_last_reply_at: None,
                mentioned_user_ids: Vec::new(),
                content: MessageContent::parse("lag test".to_owned()).unwrap(),
                created_at: time::OffsetDateTime::now_utc(),
                edited_at: None,
                deleted_at: None,
            })
            .unwrap();
    }
    let frame = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let frame = socket
                .next()
                .await
                .expect("websocket stream should yield a frame")
                .expect("websocket frame should be valid");
            if let TungsteniteMessage::Close(Some(frame)) = frame {
                break frame;
            }
        }
    })
    .await
    .expect("lagged message socket should close");
    assert_eq!(u16::from(frame.code), 1013);

    let mut reconnected = connect_websocket(&url, &bobby).await;
    reconnected
        .send(TungsteniteMessage::Text(subscribe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(
        next_websocket_json(&mut reconnected).await["type"],
        "subscribed"
    );
    reconnected.close(None).await.unwrap();
    server.abort();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn websocket_closes_and_allows_resubscribe_after_reaction_and_delivery_bus_lag(pool: PgPool) {
    let (reaction_sender, _) = tokio::sync::broadcast::channel(1);
    let (delivery_sender, _) = tokio::sync::broadcast::channel(1);
    let events = AppEvents {
        messages: tokio::sync::broadcast::channel(8).0,
        typing: tokio::sync::broadcast::channel(8).0,
        read_cursors: tokio::sync::broadcast::channel(8).0,
        reactions: reaction_sender.clone(),
        pins: tokio::sync::broadcast::channel(256).0,
        delivery_cursors: delivery_sender.clone(),
        presence: tokio::sync::broadcast::channel(8).0,
        community: tokio::sync::broadcast::channel(8).0,
    };
    let app = app_with_readiness_probe(
        pool,
        RegistrationPolicy::Open,
        100,
        None,
        Some(events),
        HashSet::new(),
        || async { true },
    );
    register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let created = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"bobby"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let conversation_id =
        Uuid::parse_str(created.json["conversation"]["id"].as_str().unwrap()).unwrap();
    let alice_id = Uuid::parse_str(
        get(&app, "/api/v1/auth/me", Some(&alice)).await.json["user"]["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            server_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let url = format!("ws://{address}/api/v1/realtime");
    let subscribe = json!({"type":"subscribe", "conversation_id":conversation_id});
    let mut socket = connect_websocket(&url, &bobby).await;
    socket
        .send(TungsteniteMessage::Text(subscribe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(next_websocket_json(&mut socket).await["type"], "subscribed");

    for sequence in 1..=1024 {
        reaction_sender
            .send(ReactionEvent {
                conversation_id,
                message_id: Uuid::now_v7(),
                user_id: alice_id,
                sequence,
                emoji: "👍".to_owned(),
                added: true,
                occurred_at: time::OffsetDateTime::now_utc(),
            })
            .unwrap();
    }
    let frame = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let frame = socket
                .next()
                .await
                .expect("websocket stream should yield a frame")
                .expect("websocket frame should be valid");
            if let TungsteniteMessage::Close(Some(frame)) = frame {
                break frame;
            }
        }
    })
    .await
    .expect("lagged reaction socket should close");
    assert_eq!(u16::from(frame.code), 1013);

    let mut socket = connect_websocket(&url, &bobby).await;
    socket
        .send(TungsteniteMessage::Text(subscribe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(next_websocket_json(&mut socket).await["type"], "subscribed");
    for sequence in 1..=1024 {
        delivery_sender
            .send(DeliveryCursorEvent {
                conversation_id,
                user_id: alice_id,
                sequence,
                occurred_at: time::OffsetDateTime::now_utc(),
            })
            .unwrap();
    }
    let frame = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let frame = socket
                .next()
                .await
                .expect("websocket stream should yield a frame")
                .expect("websocket frame should be valid");
            if let TungsteniteMessage::Close(Some(frame)) = frame {
                break frame;
            }
        }
    })
    .await
    .expect("lagged delivery-cursor socket should close");
    assert_eq!(u16::from(frame.code), 1013);

    let mut reconnected = connect_websocket(&url, &bobby).await;
    reconnected
        .send(TungsteniteMessage::Text(subscribe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(
        next_websocket_json(&mut reconnected).await["type"],
        "subscribed"
    );
    reconnected.close(None).await.unwrap();
    server.abort();
}
