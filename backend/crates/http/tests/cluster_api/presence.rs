//! Presence and invitation hints across instances.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn voice_invitation_hints_cross_instances_only_to_recipients(pool: PgPool) {
    let _guard = ONE_AT_A_TIME.lock().await;
    let options = || Options {
        cluster: Some(Uuid::now_v7()),
        voice: Some(rustchat_http::VoiceConfig {
            url: "wss://voice.example.test".into(),
            api_key: "key".into(),
            api_secret: "secret".into(),
        }),
        ..Options::default()
    };
    let first = node(pool.clone(), options());
    let second = node(pool, options());
    for name in ["ringalice", "ringbobby", "ringoutsider"] {
        register(&first.router, name).await;
    }
    let alice = sign_in_existing(&first.router, "ringalice").await;
    let bobby = sign_in_existing(&first.router, "ringbobby").await;
    let outsider = sign_in_existing(&first.router, "ringoutsider").await;
    let conversation = call(
        &first.router,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"ringbobby"})),
        Some(&alice),
    )
    .await;
    let conversation_id = conversation.json["conversation"]["id"].as_str().unwrap();
    let first_url = serve(first.router.clone()).await;
    let second_url = serve(second.router.clone()).await;
    let mut alice_socket = connect(&first_url, &alice).await;
    let mut bobby_socket = connect(&second_url, &bobby).await;
    let mut outsider_socket = connect(&second_url, &outsider).await;
    let started = call(
        &first.router,
        Method::POST,
        &format!("/api/v1/conversations/{conversation_id}/voice-calls"),
        None,
        Some(&alice),
    )
    .await;
    assert_eq!(
        started.status,
        axum::http::StatusCode::CREATED,
        "{:?}",
        started.json
    );
    let call_id = started.json["id"].as_str().unwrap();
    next_matching(&mut bobby_socket, "incoming call hint", |v| {
        v["type"] == "notification.created"
            && v["event_id"] == call_id
            && v["payload"]["kind"] == "voice_call"
    })
    .await;
    assert!(
        stays_quiet(
            &mut outsider_socket,
            Duration::from_millis(300),
            |v| v["type"] == "notification.created" && v["payload"]["kind"] == "voice_call"
        )
        .await
    );
    let response = call(
        &second.router,
        Method::POST,
        &format!("/api/v1/voice-calls/{call_id}/response"),
        Some(json!({"response":"accepted"})),
        Some(&bobby),
    )
    .await;
    assert_eq!(response.status, axum::http::StatusCode::OK);
    next_matching(&mut alice_socket, "call response hint", |v| {
        v["type"] == "notification.created"
            && v["event_id"] == call_id
            && v["payload"]["kind"] == "voice_call"
    })
    .await;
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn presence_is_shared_so_a_user_stays_online_until_their_last_socket_anywhere_closes(
    pool: PgPool,
) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let f = fixture(pool).await;
    let bobby_id = call(
        &f.node_a.router,
        Method::GET,
        "/api/v1/auth/me",
        None,
        Some(&f.bobby),
    )
    .await
    .json["user"]["id"]
        .clone();
    let about_bobby =
        move |v: &Value| v["type"] == "presence.updated" && v["payload"]["user_id"] == bobby_id;

    // Alice, on instance A, watches the conversation while bobby is offline.
    let mut alice = connect(&f.url_a, &f.alice).await;
    subscribe(&mut alice, &f.conversation).await;
    let snapshot = next_matching(&mut alice, "offline snapshot", &about_bobby).await;
    assert_eq!(snapshot["payload"]["online"], false);

    // Bobby connects on A: online once. His second socket, on B, is not a new "online".
    let mut bobby_a = connect(&f.url_a, &f.bobby).await;
    subscribe(&mut bobby_a, &f.conversation).await;
    let online = next_matching(&mut alice, "online", |v| {
        about_bobby(v) && v["payload"]["online"] == true
    })
    .await;
    assert_eq!(online["payload"]["online"], true);
    let mut bobby_b = connect(&f.url_b, &f.bobby).await;
    subscribe(&mut bobby_b, &f.conversation).await;
    assert!(
        stays_quiet(&mut alice, Duration::from_millis(1200), &about_bobby).await,
        "a second socket on another instance is not a new online transition"
    );

    // Closing the socket on A leaves him online through B; closing B's goes offline everywhere.
    bobby_a.close(None).await.unwrap();
    assert!(
        stays_quiet(&mut alice, Duration::from_millis(1500), |v| about_bobby(v)
            && v["payload"]["online"] == false)
        .await,
        "still connected through instance B"
    );
    bobby_b.close(None).await.unwrap();
    let offline = next_matching(&mut alice, "offline", |v| {
        about_bobby(v) && v["payload"]["online"] == false
    })
    .await;
    assert_eq!(offline["payload"]["online"], false);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_user_connected_on_another_instance_shows_as_online_in_the_snapshot(pool: PgPool) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let f = fixture(pool).await;
    let bobby_id = call(
        &f.node_a.router,
        Method::GET,
        "/api/v1/auth/me",
        None,
        Some(&f.bobby),
    )
    .await
    .json["user"]["id"]
        .clone();
    let mut bobby = connect(&f.url_b, &f.bobby).await;
    subscribe(&mut bobby, &f.conversation).await;

    let mut alice = connect(&f.url_a, &f.alice).await;
    subscribe(&mut alice, &f.conversation).await;
    let snapshot = next_matching(&mut alice, "bobby's status", |v| {
        v["type"] == "presence.updated" && v["payload"]["user_id"] == bobby_id
    })
    .await;
    assert_eq!(snapshot["payload"]["online"], true);
}
