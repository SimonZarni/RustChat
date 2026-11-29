mod common;

use axum::{Router, http::Method, http::StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn direct(api: &Router, cookie: &str, peer: &str) -> String {
    let reply = call(
        api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":peer})),
        Some(cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    reply.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn send(api: &Router, cookie: &str, conversation: &str, content: &str) -> String {
    let reply = call(
        api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/messages"),
        Some(json!({"client_message_id": Uuid::now_v7(), "content": content})),
        Some(cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    reply.json["message"]["id"].as_str().unwrap().to_owned()
}

async fn list(api: &Router, cookie: &str, query: &str) -> common::Reply {
    call(
        api,
        Method::GET,
        &format!("/api/v1/conversations{query}"),
        None,
        Some(cookie),
    )
    .await
}

fn entry<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("conversation {id} missing from {body}"))
}

fn order(body: &Value) -> Vec<String> {
    body["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn mark_read(api: &Router, cookie: &str, conversation: &str, sequence: i64) {
    let reply = call(
        api,
        Method::PUT,
        &format!("/api/v1/conversations/{conversation}/read-cursor"),
        Some(json!({"sequence": sequence})),
        Some(cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.json);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn list_orders_by_recent_activity_with_previews_and_unread_counts(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "listalice").await;
    let bob = sign_in(&api, "listbob").await;
    let carol = sign_in(&api, "listcarol").await;
    let with_bob = direct(&api, &alice, "listbob").await;
    let with_carol = direct(&api, &alice, "listcarol").await;

    // Empty conversations fall back to creation order and carry no activity.
    let initial = list(&api, &alice, "").await;
    assert_eq!(
        order(&initial.json),
        vec![with_carol.clone(), with_bob.clone()]
    );
    let empty = entry(&initial.json, &with_bob);
    assert!(empty["last_message"].is_null());
    assert_eq!(empty["unread_count"], 0);
    assert_eq!(empty["last_activity_at"], empty["created_at"]);

    // Messages from others move a conversation up and count as unread.
    send(&api, &bob, &with_bob, "first from bob").await;
    send(&api, &bob, &with_bob, "second   from\n bob  ").await;
    let after = list(&api, &alice, "").await;
    assert_eq!(
        order(&after.json),
        vec![with_bob.clone(), with_carol.clone()]
    );
    let item = entry(&after.json, &with_bob);
    assert_eq!(item["unread_count"], 2);
    assert_eq!(
        item["last_message"]["text"], "second from bob",
        "whitespace is collapsed"
    );
    assert_eq!(item["last_message"]["sender_username"], "listbob");
    assert_eq!(item["last_message"]["has_attachments"], false);
    assert_eq!(item["last_message"]["sequence"], 2);

    // Own messages reorder the list but are never unread for their sender.
    send(&api, &alice, &with_carol, "hello carol").await;
    let own = list(&api, &alice, "").await;
    assert_eq!(order(&own.json), vec![with_carol.clone(), with_bob.clone()]);
    let item = entry(&own.json, &with_carol);
    assert_eq!(item["unread_count"], 0);
    assert_eq!(item["last_message"]["text"], "hello carol");
    assert_eq!(item["last_message"]["sender_username"], "listalice");
    // The same message is unread for the recipient.
    assert_eq!(
        entry(&list(&api, &carol, "").await.json, &with_carol)["unread_count"],
        1
    );

    // Advancing the read cursor reduces the count message by message.
    mark_read(&api, &alice, &with_bob, 1).await;
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &with_bob)["unread_count"],
        1
    );
    mark_read(&api, &alice, &with_bob, 2).await;
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &with_bob)["unread_count"],
        0
    );
    // Reading does not reorder.
    assert_eq!(
        order(&list(&api, &alice, "").await.json),
        vec![with_carol, with_bob]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn previews_are_truncated_and_follow_edits(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "prevalice").await;
    let bob = sign_in(&api, "prevbob").await;
    let conversation = direct(&api, &alice, "prevbob").await;
    let long = "é".repeat(300);
    let message = send(&api, &bob, &conversation, &long).await;
    let text = list(&api, &alice, "").await.json["conversations"][0]["last_message"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        text.chars().count(),
        120,
        "truncated on characters, not bytes"
    );
    let edited = call(
        &api,
        Method::PATCH,
        &format!("/api/v1/conversations/{conversation}/messages/{message}"),
        Some(json!({"content": "edited text"})),
        Some(&bob),
    )
    .await;
    assert_eq!(edited.status, StatusCode::OK, "{:?}", edited.json);
    assert_eq!(
        list(&api, &alice, "").await.json["conversations"][0]["last_message"]["text"],
        "edited text"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleted_messages_leave_previews_and_unread_but_not_the_ordering(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "delalice").await;
    let bob = sign_in(&api, "delbob").await;
    sign_in(&api, "delcarol").await;
    let with_bob = direct(&api, &alice, "delbob").await;
    let with_carol = direct(&api, &alice, "delcarol").await;
    let first = send(&api, &bob, &with_bob, "keep me").await;
    let second = send(&api, &bob, &with_bob, "secret to be deleted").await;
    assert_eq!(
        entry(&list(&api, &alice, "").await.json, &with_bob)["unread_count"],
        2
    );

    let deleted = call(
        &api,
        Method::DELETE,
        &format!("/api/v1/conversations/{with_bob}/messages/{second}"),
        None,
        Some(&bob),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{:?}", deleted.json);
    let body = list(&api, &alice, "").await.json;
    let item = entry(&body, &with_bob);
    assert_eq!(item["unread_count"], 1, "a deleted message is not unread");
    assert_eq!(
        item["last_message"]["text"], "keep me",
        "deleted text never previews"
    );
    assert!(!body.to_string().contains("secret to be deleted"));

    // Deleting the last visible message empties the preview and the count.
    call(
        &api,
        Method::DELETE,
        &format!("/api/v1/conversations/{with_bob}/messages/{first}"),
        None,
        Some(&bob),
    )
    .await;
    let body = list(&api, &alice, "").await.json;
    let item = entry(&body, &with_bob);
    assert!(item["last_message"].is_null(), "{item}");
    assert_eq!(item["unread_count"], 0);
    // The conversation keeps its place: deletion does not rewind activity.
    assert_eq!(order(&body), vec![with_bob, with_carol]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn attachment_only_messages_preview_without_text(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "attalice").await;
    let bob = sign_in(&api, "attbob").await;
    let conversation = direct(&api, &alice, "attbob").await;
    send(&api, &bob, &conversation, "a caption").await;
    let id = Uuid::now_v7();
    let conversation_uuid = Uuid::parse_str(&conversation).unwrap();
    let bob_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='attbob'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE conversations SET last_sequence = 2, last_message_at = now() WHERE id=$1")
        .bind(conversation_uuid)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,sequence,sender_id,client_message_id,content,request_fingerprint,created_at) VALUES($1,$2,2,$3,$4,'',decode(repeat('00',32),'hex'),now())")
        .bind(id)
        .bind(conversation_uuid)
        .bind(bob_id)
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO message_attachments(id,conversation_id,owner_id,message_id,position,storage_key,upload_key,file_name,media_type,byte_size,state,created_at,expires_at) VALUES($1,$2,$3,$4,0,'k','u','secret-name.png','image/png',10,'ready',now(),now()+interval '1 day')")
        .bind(Uuid::now_v7())
        .bind(conversation_uuid)
        .bind(bob_id)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let body = list(&api, &alice, "").await.json;
    let item = entry(&body, &conversation);
    assert!(item["last_message"]["text"].is_null(), "{item}");
    assert_eq!(item["last_message"]["has_attachments"], true);
    assert_eq!(item["unread_count"], 2);
    // File names are not part of the list payload.
    assert!(!body.to_string().contains("secret-name.png"));
}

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
async fn paging_is_stable_when_activity_moves_conversations_between_pages(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "pagealice").await;
    let mut conversations = Vec::new();
    for index in 1..=5 {
        let name = format!("pagepeer{index}");
        sign_in(&api, &name).await;
        let id = direct(&api, &alice, &name).await;
        send(&api, &alice, &id, &format!("hello {index}")).await;
        conversations.push(id);
    }
    // Newest activity first: peer5 .. peer1.
    let expected: Vec<String> = conversations.iter().rev().cloned().collect();
    let first = list(&api, &alice, "?limit=2").await;
    assert_eq!(order(&first.json), expected[..2].to_vec());
    let cursor = first.json["next_cursor"].as_str().unwrap().to_owned();

    // Between page requests one already-loaded conversation and one not yet
    // loaded both receive new messages and jump to the top of the list.
    send(&api, &alice, &expected[0], "bump a loaded one").await;
    send(&api, &alice, &expected[4], "bump an unseen one").await;

    let second = list(&api, &alice, &format!("?limit=2&before={cursor}")).await;
    assert_eq!(second.status, StatusCode::OK, "{:?}", second.json);
    // No duplicates of anything already delivered, and the page picks up where
    // the first one ended instead of shifting with the moved conversations.
    assert_eq!(order(&second.json), expected[2..4].to_vec());
    assert!(second.json["next_cursor"].is_null(), "{}", second.json);
    // A fresh first page reflects the new activity, so the client can reconcile.
    let fresh = list(&api, &alice, "").await;
    assert_eq!(
        order(&fresh.json)[..2].to_vec(),
        vec![expected[4].clone(), expected[0].clone()]
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn conversations_with_identical_activity_time_page_deterministically(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "tiealice").await;
    let mut ids = Vec::new();
    for index in 1..=5 {
        let name = format!("tiepeer{index}");
        sign_in(&api, &name).await;
        ids.push(direct(&api, &alice, &name).await);
    }
    sqlx::query(
        "UPDATE conversations SET last_message_at = '2026-01-01T00:00:00Z' WHERE id = ANY($1)",
    )
    .bind(
        ids.iter()
            .map(|id| Uuid::parse_str(id).unwrap())
            .collect::<Vec<_>>(),
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut seen = Vec::new();
    let mut query = "?limit=2".to_owned();
    loop {
        let page = list(&api, &alice, &query).await;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.json);
        seen.extend(order(&page.json));
        match page.json["next_cursor"].as_str() {
            Some(cursor) => query = format!("?limit=2&before={cursor}"),
            None => break,
        }
    }
    let mut expected = ids.clone();
    expected.sort_by(|a, b| b.cmp(a));
    assert_eq!(
        seen, expected,
        "ties break on conversation id, newest first"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn malformed_cursors_and_non_members_are_rejected(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "curalice").await;
    sign_in(&api, "curbob").await;
    let conversation = direct(&api, &alice, "curbob").await;
    for bad in [
        "garbage",
        "1_nope",
        "x_00000000-0000-0000-0000-000000000000",
        "-",
    ] {
        assert_eq!(
            list(&api, &alice, &format!("?before={bad}")).await.status,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    // The old bare-UUID cursor is no longer accepted.
    assert_eq!(
        list(&api, &alice, &format!("?before={conversation}"))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    // Someone outside the conversation sees neither it nor its activity.
    let outsider = sign_in(&api, "curoutsider").await;
    send(&api, &alice, &conversation, "private words").await;
    let body = list(&api, &outsider, "").await.json;
    assert!(body["conversations"].as_array().unwrap().is_empty());
    assert!(!body.to_string().contains("private words"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn migration_backfill_derives_last_message_at_from_existing_messages(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "backalice").await;
    sign_in(&api, "backbob").await;
    let conversation = direct(&api, &alice, "backbob").await;
    send(&api, &alice, &conversation, "one").await;
    send(&api, &alice, &conversation, "two").await;
    let uuid = Uuid::parse_str(&conversation).unwrap();
    let newest: time::OffsetDateTime =
        sqlx::query_scalar("SELECT max(created_at) FROM messages WHERE conversation_id=$1")
            .bind(uuid)
            .fetch_one(&pool)
            .await
            .unwrap();
    // Simulate rows that predate the column, then run the migration's backfill.
    sqlx::query("UPDATE conversations SET last_message_at = NULL WHERE id=$1")
        .bind(uuid)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE conversations c SET last_message_at = latest.at FROM (SELECT conversation_id, max(created_at) AS at FROM messages GROUP BY conversation_id) latest WHERE latest.conversation_id = c.id")
        .execute(&pool)
        .await
        .unwrap();
    let stored: time::OffsetDateTime =
        sqlx::query_scalar("SELECT last_message_at FROM conversations WHERE id=$1")
            .bind(uuid)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, newest);
}

async fn rewind(api: &Router, cookie: &str, conversation: &str, sequence: i64) -> common::Reply {
    call(
        api,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/read-cursor/rewind"),
        Some(json!({"sequence": sequence})),
        Some(cookie),
    )
    .await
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
