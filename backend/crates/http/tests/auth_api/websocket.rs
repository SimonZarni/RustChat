//! The realtime WebSocket: acknowledgements, reconnects and slow readers.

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
async fn websocket_delivery_ack_is_authenticated_scoped_and_persisted(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    register(&app, "bobby").await;
    register(&app, "carol").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let carol = login_cookie(&app, "carol").await;
    let bobby_id = get(&app, "/api/v1/auth/me", Some(&bobby)).await.json["user"]["id"].clone();
    let conversation = send(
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
    let conversation_id = conversation.json["conversation"]["id"].as_str().unwrap();
    let _message = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{conversation_id}/messages"),
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"delivered"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;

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

    let mut bobby_socket = connect_websocket(&url, &bobby).await;
    bobby_socket
        .send(TungsteniteMessage::Text(
            json!({"type":"subscribe", "conversation_id":conversation_id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(
        next_websocket_json(&mut bobby_socket).await["type"],
        "subscribed"
    );
    let initial_presence = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(initial_presence["type"], "presence.updated");
    assert_eq!(initial_presence["payload"]["online"], false);

    let community = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities",
            body: Some(json!({"name":"Realtime club", "description":""})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let community_id = community.json["community"]["id"].as_str().unwrap();
    let invite = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/invites"),
            body: Some(json!({"max_uses":1, "ttl_seconds":600})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let joined = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/communities/join",
            body: Some(json!({"invite_code":invite.json["invite_code"]})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK);
    let member_update = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(member_update["type"], "members.updated");
    assert_eq!(member_update["payload"]["community_id"], community_id);
    let channel_created = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/communities/{community_id}/channels"),
            body: Some(json!({"name":"chat", "description":""})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(channel_created.status, StatusCode::CREATED);
    let channel_update = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(channel_update["type"], "channels.updated");
    assert_eq!(channel_update["payload"]["community_id"], community_id);

    let mut carol_socket = connect_websocket(&url, &carol).await;
    carol_socket
        .send(TungsteniteMessage::Text(
            json!({"type":"subscribe", "conversation_id":conversation_id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let denied = next_websocket_json(&mut carol_socket).await;
    assert_eq!(denied["type"], "error");
    assert_eq!(denied["code"], "NOT_FOUND");
    let channel_id = channel_created.json["channel"]["id"].as_str().unwrap();
    let renamed_channel = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("/api/v1/communities/{community_id}/channels/{channel_id}"),
            body: Some(
                json!({"name":"chat-renamed", "description":"", "read_only":false, "position":0}),
            ),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(renamed_channel.status, StatusCode::OK);
    assert_eq!(
        next_websocket_json(&mut bobby_socket).await["type"],
        "channels.updated"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(150), carol_socket.next())
            .await
            .is_err()
    );

    let hidden = send(&app, Call {
        method: Method::PATCH,
        uri: "/api/v1/auth/privacy",
        body: Some(json!({"discoverable":true,"profile_visibility":"everyone","presence_visible":false})),
        cookie: Some(&alice),
        origin: Some(ORIGIN),
    }).await;
    assert_eq!(hidden.status, StatusCode::OK);
    let hidden_presence = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(hidden_presence["type"], "presence.updated");
    assert_eq!(hidden_presence["payload"]["online"], Value::Null);

    let mut alice_socket_first = connect_websocket(&url, &alice).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(150), bobby_socket.next())
            .await
            .is_err()
    );
    let visible = send(&app, Call {
        method: Method::PATCH,
        uri: "/api/v1/auth/privacy",
        body: Some(json!({"discoverable":true,"profile_visibility":"everyone","presence_visible":true})),
        cookie: Some(&alice),
        origin: Some(ORIGIN),
    }).await;
    assert_eq!(visible.status, StatusCode::OK);
    let online_presence = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(online_presence["payload"]["online"], true);
    assert!(
        tokio::time::timeout(Duration::from_millis(150), carol_socket.next())
            .await
            .is_err()
    );

    let mut alice_socket_second = connect_websocket(&url, &alice).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(150), bobby_socket.next())
            .await
            .is_err()
    );
    alice_socket_first.close(None).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(150), bobby_socket.next())
            .await
            .is_err()
    );
    alice_socket_second.close(None).await.unwrap();
    let offline_presence = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(offline_presence["payload"]["online"], false);

    bobby_socket
        .send(TungsteniteMessage::Text(
            json!({"type":"ack", "conversation_id":conversation_id, "sequence":1})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let ack = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(ack["type"], "delivery_ack");
    assert_eq!(ack["sequence"], 1);

    let cursors_uri = format!("/api/v1/conversations/{conversation_id}/delivery-cursors");
    let visible = get(&app, &cursors_uri, Some(&alice)).await;
    assert!(
        visible.json["cursors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cursor| { cursor["user_id"] == bobby_id && cursor["sequence"] == 1 })
    );

    bobby_socket
        .send(TungsteniteMessage::Text(
            json!({"type":"ack", "conversation_id":conversation_id, "sequence":2})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let invalid = next_websocket_json(&mut bobby_socket).await;
    assert_eq!(invalid["type"], "error");
    assert_eq!(invalid["code"], "INVALID_DELIVERY_CURSOR");

    bobby_socket.close(None).await.unwrap();
    carol_socket.close(None).await.unwrap();
    server.abort();
}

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
async fn websocket_disconnects_a_real_slow_reader_after_send_timeout(pool: PgPool) {
    let (message_sender, _) = tokio::sync::broadcast::channel(16_384);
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
    socket
        .send(TungsteniteMessage::Text(
            json!({"type":"subscribe", "conversation_id":conversation_id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(next_websocket_json(&mut socket).await["type"], "subscribed");

    // Never read from the client socket. Large valid message frames force real
    // TCP backpressure, exercising the gateway's write timeout rather than a mock sink.
    let content = "x".repeat(4_000);
    for sequence in 1..=8_192 {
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
                content: MessageContent::parse(content.clone()).unwrap(),
                created_at: time::OffsetDateTime::now_utc(),
                edited_at: None,
                deleted_at: None,
            })
            .unwrap();
    }
    tokio::time::sleep(Duration::from_secs(6)).await;
    let close_or_disconnect = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            match socket.next().await {
                Some(Ok(TungsteniteMessage::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(
        close_or_disconnect.is_ok(),
        "stalled WebSocket reader must be disconnected within the bounded send timeout"
    );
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
