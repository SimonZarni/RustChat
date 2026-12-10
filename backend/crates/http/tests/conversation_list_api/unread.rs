//! Unread counts and read position.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn blocked_senders_are_hidden_from_previews_and_unread_counts(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "blkalice").await;
    let bob = sign_in(&api, "blkbob").await;
    let carol = sign_in(&api, "blkcarol").await;
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["blkbob","blkcarol"]})),
        Some(&alice),
    )
    .await;
    let conversation = group.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    send(&api, &bob, &conversation, "from bob").await;
    send(&api, &carol, &conversation, "from carol").await;
    let before = list(&api, &alice, "").await.json;
    assert_eq!(entry(&before, &conversation)["unread_count"], 2);
    assert_eq!(
        entry(&before, &conversation)["last_message"]["text"],
        "from carol"
    );

    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"blkcarol"})),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    // The blocker no longer sees the blocked member's message or count it.
    let body = list(&api, &alice, "").await.json;
    let item = entry(&body, &conversation);
    assert_eq!(item["unread_count"], 1, "{item}");
    assert_eq!(item["last_message"]["text"], "from bob");
    assert!(!body.to_string().contains("from carol"));

    // The block works in both directions: the blocked member loses the blocker's messages.
    send(&api, &alice, &conversation, "from alice").await;
    let carols = list(&api, &carol, "").await.json;
    let item = entry(&carols, &conversation);
    assert_ne!(item["last_message"]["text"], "from alice", "{item}");
    assert!(!carols.to_string().contains("from alice"));
    // Unrelated members still see everything.
    assert_eq!(
        entry(&list(&api, &bob, "").await.json, &conversation)["last_message"]["text"],
        "from alice"
    );

    // In a direct conversation a block leaves nothing of the peer's messages to preview.
    let dm = direct(&api, &alice, "blkbob").await;
    send(&api, &bob, &dm, "dm from bob").await;
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"blkbob"})),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let body = list(&api, &alice, "").await.json;
    let item = entry(&body, &dm);
    assert!(item["last_message"].is_null(), "{item}");
    assert_eq!(item["unread_count"], 0);
    assert!(!body.to_string().contains("dm from bob"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unread_counts_are_capped_and_exact_below_the_cap(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "capalice").await;
    sign_in(&api, "capbob").await;
    let conversation = direct(&api, &alice, "capbob").await;
    let conversation_uuid = Uuid::parse_str(&conversation).unwrap();
    let bob_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='capbob'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,sequence,sender_id,client_message_id,content,request_fingerprint,created_at) SELECT gen_random_uuid(),$1,g,$2,gen_random_uuid(),'m'||g,decode(repeat('00',32),'hex'),now() FROM generate_series(1,150) g")
        .bind(conversation_uuid)
        .bind(bob_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE conversations SET last_sequence=150,last_message_at=now() WHERE id=$1")
        .bind(conversation_uuid)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &conversation)["unread_count"],
        100
    );
    mark_read(&api, &alice, &conversation, 100).await;
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &conversation)["unread_count"],
        50
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn marking_unread_moves_the_read_position_back_and_restores_the_unread_count(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "unralice").await;
    let bob = sign_in(&api, "unrbob").await;
    let outsider = sign_in(&api, "unroutsider").await;
    let dm = direct(&api, &alice, "unrbob").await;
    for text in ["one", "two", "three", "four"] {
        send(&api, &bob, &dm, text).await;
    }
    mark_read(&api, &alice, &dm, 4).await;
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &dm)["unread_count"],
        0
    );

    // Marking from message 3 unread leaves the two newest unread again.
    let moved = rewind(&api, &alice, &dm, 2).await;
    assert_eq!(moved.status, StatusCode::OK, "{:?}", moved.json);
    assert_eq!(moved.json["cursor"]["sequence"], 2);
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &dm)["unread_count"],
        2
    );
    let cursors = call(
        &api,
        Method::GET,
        &format!("/api/v1/conversations/{dm}/read-cursors"),
        None,
        Some(&alice),
    )
    .await;
    assert!(
        cursors.json["cursors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cursor| cursor["sequence"] == 2)
    );

    // It only ever moves backwards: a higher value changes nothing, and reading still advances.
    assert_eq!(
        rewind(&api, &alice, &dm, 3).await.json["cursor"]["sequence"],
        2
    );
    assert_eq!(
        rewind(&api, &alice, &dm, 0).await.json["cursor"]["sequence"],
        0
    );
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &dm)["unread_count"],
        4
    );
    mark_read(&api, &alice, &dm, 4).await;
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &dm)["unread_count"],
        0
    );

    // Positions outside what exists are rejected, and the position is the caller's own.
    for sequence in [-1, 5] {
        let rejected = rewind(&api, &alice, &dm, sequence).await;
        assert_eq!(
            rejected.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{sequence}: {:?}",
            rejected.json
        );
        assert_eq!(rejected.json["error"]["code"], "INVALID_READ_CURSOR");
    }
    assert_eq!(
        entry(&list(&api, &bob, "").await.json, &dm)["unread_count"],
        0,
        "bob's own position is untouched"
    );
    assert_eq!(
        rewind(&api, &outsider, &dm, 1).await.status,
        StatusCode::NOT_FOUND
    );
    let anonymous = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{dm}/read-cursor/rewind"),
        Some(json!({"sequence": 1})),
        None,
    )
    .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}
