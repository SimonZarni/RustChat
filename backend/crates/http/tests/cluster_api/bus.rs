//! The event bus, outbox leases and resynchronization.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn unopened_group_activity_refreshes_members_across_instances_without_notifications(
    pool: PgPool,
) {
    let _guard = ONE_AT_A_TIME.lock().await;
    let options = || Options {
        cluster: Some(Uuid::now_v7()),
        ..Options::default()
    };
    let first = node(pool.clone(), options());
    let second = node(pool, options());
    for name in ["hintalice", "hintbobby", "hintcarol", "hintoutsider"] {
        register(&first.router, name).await;
    }
    let alice = sign_in_existing(&first.router, "hintalice").await;
    let bobby = sign_in_existing(&first.router, "hintbobby").await;
    let outsider = sign_in_existing(&first.router, "hintoutsider").await;
    let created = call(
        &first.router,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["hintbobby","hintcarol"]})),
        Some(&alice),
    )
    .await;
    assert_eq!(
        created.status,
        axum::http::StatusCode::CREATED,
        "{:?}",
        created.json
    );
    let id = created.json["conversation"]["id"].as_str().unwrap();
    let muted = call(&first.router, Method::PUT, &format!("/api/v1/conversations/{id}/notification-preferences"), Some(json!({"messages_enabled":true,"mentions_enabled":true,"muted":true,"muted_until":null})), Some(&bobby)).await;
    assert_eq!(muted.status, axum::http::StatusCode::OK, "{:?}", muted.json);
    let url = serve(second.router.clone()).await;
    let mut recipient = connect(&url, &bobby).await;
    let mut stranger = connect(&url, &outsider).await;
    let sent = call(
        &first.router,
        Method::POST,
        &format!("/api/v1/conversations/{id}/messages"),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"new group activity"})),
        Some(&alice),
    )
    .await;
    assert_eq!(
        sent.status,
        axum::http::StatusCode::CREATED,
        "{:?}",
        sent.json
    );
    let hint = next_matching(&mut recipient, "private activity hint", |v| {
        v["type"] == "conversation.activity"
    })
    .await;
    assert!(hint.get("conversation_id").is_none());
    assert!(!hint.to_string().contains("new group activity"));
    assert!(
        stays_quiet(&mut stranger, Duration::from_millis(500), |v| v["type"]
            == "conversation.activity")
        .await
    );
    let list = call(
        &second.router,
        Method::GET,
        "/api/v1/conversations?limit=100",
        None,
        Some(&bobby),
    )
    .await;
    let entry = list.json["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap();
    assert_eq!(entry["last_message"]["text"], "new group activity");
    assert_eq!(entry["unread_count"], 1);
    let inbox = call(
        &second.router,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&bobby),
    )
    .await;
    assert_eq!(inbox.json["unread_count"], 0);
    let message = sent.json["message"]["id"].as_str().unwrap();
    let edited = call(
        &first.router,
        Method::PATCH,
        &format!("/api/v1/conversations/{id}/messages/{message}"),
        Some(json!({"content":"edited"})),
        Some(&alice),
    )
    .await;
    assert_eq!(edited.status, axum::http::StatusCode::OK);
    next_matching(&mut recipient, "edit hint", |v| {
        v["type"] == "conversation.activity"
    })
    .await;
    let hidden = call(&first.router, Method::POST, &format!("/api/v1/conversations/{id}/messages"), Some(json!({"client_message_id":Uuid::now_v7(),"content":"thread only","thread_root_id":message})), Some(&alice)).await;
    assert_eq!(
        hidden.status,
        axum::http::StatusCode::CREATED,
        "{:?}",
        hidden.json
    );
    assert!(
        stays_quiet(&mut recipient, Duration::from_millis(500), |v| v["type"]
            == "conversation.activity")
        .await
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_lost_notification_connection_makes_sockets_resynchronize(pool: PgPool) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let f = fixture(pool).await;
    let mut alice = connect(&f.url_a, &f.alice).await;
    subscribe(&mut alice, &f.conversation).await;

    f.node_a.resync.send(()).unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match alice.next().await {
                Some(Ok(Frame::Close(Some(frame)))) => return u16::from(frame.code),
                Some(Ok(_)) => {}
                other => panic!("expected a close frame, got {other:?}"),
            }
        }
    })
    .await
    .expect("close frame");
    assert_eq!(closed, 1013, "try again later: reconnect and resync");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn instances_claim_disjoint_outbox_events_with_a_lease(pool: PgPool) {
    let _serial = ONE_AT_A_TIME.lock().await;
    // No dispatchers here, so the events stay pending until the test claims them.
    let plain = app(pool.clone(), Options::default());
    register(&plain, "alice").await;
    register(&plain, "bobby").await;
    let alice = sign_in_existing(&plain, "alice").await;
    let created = call(
        &plain,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type": "direct", "username": "bobby"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    for n in 0..6 {
        let sent = call(
            &plain,
            Method::POST,
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(json!({"client_message_id": Uuid::now_v7(), "content": format!("m{n}")})),
            Some(&alice),
        )
        .await;
        assert_eq!(sent.status, axum::http::StatusCode::CREATED);
    }

    let (first, second) = (
        PgOutboxRepository::new(pool.clone()),
        PgOutboxRepository::new(pool.clone()),
    );
    let (a, b) = tokio::join!(first.pending_messages(3), second.pending_messages(3));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!((a.len(), b.len()), (3, 3), "each instance claims a batch");
    let ids: HashSet<_> = a.iter().chain(b.iter()).map(|m| m.id).collect();
    assert_eq!(ids.len(), 6, "no event is claimed twice");
    assert!(
        first.pending_messages(10).await.unwrap().is_empty(),
        "claimed events are leased"
    );

    // If the claimer dies, the lease expires and another instance takes over.
    sqlx::query("UPDATE outbox_events SET claimed_until = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    let retaken = second.pending_messages(10).await.unwrap();
    assert_eq!(retaken.len(), 6);
    for message in &retaken {
        second.mark_message_published(message.id).await.unwrap();
    }
    assert!(
        first.pending_messages(10).await.unwrap().is_empty(),
        "published events are done"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_event_bus_reaches_other_instances_but_not_the_publisher(pool: PgPool) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let received_a = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let received_b = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let recorder = |sink: &Arc<Mutex<Vec<(String, Value)>>>| -> rustchat_infrastructure::cluster::RemoteHandler {
        let sink = sink.clone();
        Arc::new(move |topic, payload| sink.lock().unwrap().push((topic.to_owned(), payload)))
    };
    let no_gap: rustchat_infrastructure::cluster::GapHandler = Arc::new(|| {});
    let bus_a = PgEventBus::start(
        pool.clone(),
        Uuid::now_v7(),
        recorder(&received_a),
        no_gap.clone(),
    );
    let _bus_b = PgEventBus::start(pool, Uuid::now_v7(), recorder(&received_b), no_gap);

    // The listeners subscribe asynchronously, so keep publishing until the other side hears one.
    let heard = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            bus_a.publish("typing", json!({"hello": "world"}));
            tokio::time::sleep(Duration::from_millis(100)).await;
            if !received_b.lock().unwrap().is_empty() {
                return;
            }
        }
    })
    .await;
    assert!(heard.is_ok(), "instance B never received the event");
    assert_eq!(
        received_b.lock().unwrap()[0],
        ("typing".to_owned(), json!({"hello": "world"}))
    );
    assert!(
        received_a.lock().unwrap().is_empty(),
        "an instance must not receive its own events"
    );

    // Oversized events are dropped instead of failing the database call.
    let before = received_b.lock().unwrap().len();
    bus_a.publish("typing", json!({"big": "x".repeat(10_000)}));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        received_b
            .lock()
            .unwrap()
            .iter()
            .skip(before)
            .all(|(_, payload)| payload.get("big").is_none()),
        "an event over the notification limit must not be delivered"
    );
}
