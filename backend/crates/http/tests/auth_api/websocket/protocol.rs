//! Control messages: replies, refusals and the frames that end a connection.

use super::*;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("ws://{address}/api/v1/realtime")
}

async fn exchange(socket: &mut Socket, command: Value) -> Value {
    socket
        .send(TungsteniteMessage::Text(command.to_string().into()))
        .await
        .unwrap();
    next_websocket_json(socket).await
}

async fn close_code(socket: &mut Socket, frame: TungsteniteMessage) -> u16 {
    socket.send(frame).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(Ok(TungsteniteMessage::Close(Some(close)))) = socket.next().await {
                return close.code.into();
            }
        }
    })
    .await
    .expect("websocket was not closed")
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn websocket_control_messages_are_answered_or_refused(pool: PgPool) {
    let app = app(pool);
    register(&app, "alice").await;
    register(&app, "bobby").await;
    let alice = login_cookie(&app, "alice").await;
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
    let id = created.json["conversation"]["id"].as_str().unwrap();
    let url = serve(app).await;
    let mut socket = connect_websocket(&url, &alice).await;

    // Commands about a conversation that was never subscribed are refused.
    for command in [
        json!({"type":"typing", "conversation_id":id, "active":true}),
        json!({"type":"ack", "conversation_id":id, "sequence":0}),
        json!({"type":"subscribe", "conversation_id":Uuid::now_v7()}),
    ] {
        let reply = exchange(&mut socket, command).await;
        assert_eq!(reply["type"], "error", "{reply}");
        assert_eq!(reply["code"], "NOT_FOUND", "{reply}");
    }
    for kind in ["subscribe", "unsubscribe"] {
        let reply = exchange(&mut socket, json!({"type":kind, "conversation_id":"x"})).await;
        assert_eq!(reply["code"], "BAD_REQUEST", "{reply}");
        assert!(reply.get("conversation_id").is_none_or(Value::is_null));
    }

    let reply = exchange(
        &mut socket,
        json!({"type":"subscribe", "conversation_id":id}),
    )
    .await;
    assert_eq!(reply["type"], "subscribed", "{reply}");
    assert_eq!(
        next_websocket_json(&mut socket).await["type"],
        "presence.updated"
    );
    let reply = exchange(
        &mut socket,
        json!({"type":"typing", "conversation_id":id, "active":true}),
    )
    .await;
    assert_eq!(reply["type"], "typing_ack", "{reply}");
    let reply = exchange(
        &mut socket,
        json!({"type":"ack", "conversation_id":id, "sequence":99}),
    )
    .await;
    assert_eq!(reply["code"], "INVALID_DELIVERY_CURSOR", "{reply}");
    let reply = exchange(
        &mut socket,
        json!({"type":"unsubscribe", "conversation_id":id}),
    )
    .await;
    assert_eq!(reply["type"], "unsubscribed", "{reply}");

    let binary = TungsteniteMessage::Binary(vec![1].into());
    assert_eq!(close_code(&mut socket, binary).await, 1003);
    let mut socket = connect_websocket(&url, &alice).await;
    let garbage = TungsteniteMessage::Text("not a command".into());
    assert_eq!(close_code(&mut socket, garbage).await, 1008);
}
