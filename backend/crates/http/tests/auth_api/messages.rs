//! Sending messages, replies and mentions.

use axum::http::{Method, StatusCode};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::harness::{Call, ORIGIN, add_reaction_call, app, get, login_cookie, register, send};
#[sqlx::test(migrator = "MIGRATOR")]
async fn message_send_is_ordered_idempotent_and_member_scoped(pool: PgPool) {
    let app = app(pool.clone());
    register(&app, "alice").await;
    register(&app, "bobby").await;
    register(&app, "carol").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let carol = login_cookie(&app, "carol").await;

    let direct = send(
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
    assert_eq!(direct.status, StatusCode::CREATED);
    let conversation_id = direct.json["conversation"]["id"].as_str().unwrap();
    let send_uri = format!("/api/v1/conversations/{conversation_id}/messages");
    let client_id = Uuid::now_v7();

    let first = send(
        &app,
        Call {
            method: Method::POST,
            uri: &send_uri,
            body: Some(json!({"client_message_id":client_id, "content":"hello"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.json);
    assert_eq!(first.json["message"]["sequence"], 1);
    let retry = send(
        &app,
        Call {
            method: Method::POST,
            uri: &send_uri,
            body: Some(json!({"client_message_id":client_id, "content":"hello"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(retry.status, StatusCode::CREATED);
    assert_eq!(retry.json["message"]["id"], first.json["message"]["id"]);
    assert_eq!(retry.json["message"]["sequence"], 1);

    let conflict = send(
        &app,
        Call {
            method: Method::POST,
            uri: &send_uri,
            body: Some(json!({"client_message_id":client_id, "content":"different"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.error_code(), "IDEMPOTENCY_CONFLICT");

    let second = send(
        &app,
        Call {
            method: Method::POST,
            uri: &send_uri,
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"world"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED);
    assert_eq!(second.json["message"]["sequence"], 2);

    let delivery_cursor_uri = format!("/api/v1/conversations/{conversation_id}/delivery-cursor");
    let delivery_cursors_uri = format!("/api/v1/conversations/{conversation_id}/delivery-cursors");
    let delivered = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &delivery_cursor_uri,
            body: Some(json!({"sequence":2})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(delivered.status, StatusCode::OK, "{:?}", delivered.json);
    assert_eq!(delivered.json["cursor"]["sequence"], 2);
    let regressed_delivery = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &delivery_cursor_uri,
            body: Some(json!({"sequence":1})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(regressed_delivery.json["cursor"]["sequence"], 2);
    let visible_delivery = get(&app, &delivery_cursors_uri, Some(&alice)).await;
    assert_eq!(visible_delivery.status, StatusCode::OK);
    assert!(
        visible_delivery.json["cursors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cursor| cursor["sequence"] == 2)
    );
    assert_eq!(
        send(
            &app,
            Call {
                method: Method::PUT,
                uri: &delivery_cursor_uri,
                body: Some(json!({"sequence":3})),
                cookie: Some(&bobby),
                origin: Some(ORIGIN),
            },
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        get(&app, &delivery_cursors_uri, Some(&carol)).await.status,
        StatusCode::NOT_FOUND
    );

    let first_message_id = first.json["message"]["id"].as_str().unwrap();
    let reaction_uri =
        format!("/api/v1/conversations/{conversation_id}/messages/{first_message_id}/reactions");
    let alice_reaction = send(&app, add_reaction_call(&reaction_uri, &alice)).await;
    assert_eq!(alice_reaction.status, StatusCode::OK);
    assert!(alice_reaction.json["changed"].as_bool().unwrap());
    assert_eq!(alice_reaction.json["reactions"][0]["count"], 1);
    let duplicate_reaction = send(&app, add_reaction_call(&reaction_uri, &alice)).await;
    assert_eq!(duplicate_reaction.status, StatusCode::OK);
    assert!(!duplicate_reaction.json["changed"].as_bool().unwrap());

    let bobby_reaction = send(&app, add_reaction_call(&reaction_uri, &bobby)).await;
    assert_eq!(bobby_reaction.status, StatusCode::OK);
    assert_eq!(bobby_reaction.json["reactions"][0]["count"], 2);
    let unsupported_reaction = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &reaction_uri,
            body: Some(json!({"emoji":"not emoji"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        unsupported_reaction.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(unsupported_reaction.error_code(), "INVALID_REACTION");
    let reaction_list = get(
        &app,
        &format!(
            "/api/v1/conversations/{conversation_id}/reactions?message_ids={first_message_id}"
        ),
        Some(&alice),
    )
    .await;
    assert_eq!(reaction_list.status, StatusCode::OK);
    assert_eq!(reaction_list.json["reactions"][0]["count"], 2);
    assert!(
        reaction_list.json["reactions"][0]["reacted_by_me"]
            .as_bool()
            .unwrap()
    );
    assert_eq!(
        get(
            &app,
            &format!(
                "/api/v1/conversations/{conversation_id}/reactions?message_ids={first_message_id}"
            ),
            Some(&carol)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    let removed_reaction = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &reaction_uri,
            body: Some(json!({"emoji":"👍"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(removed_reaction.status, StatusCode::OK);
    assert_eq!(removed_reaction.json["reactions"][0]["count"], 1);
    assert!(
        !removed_reaction.json["reactions"][0]["reacted_by_me"]
            .as_bool()
            .unwrap()
    );
    assert_eq!(
        send(&app, add_reaction_call(&reaction_uri, &carol))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let read_cursor_uri = format!("/api/v1/conversations/{conversation_id}/read-cursor");
    let read_cursors_uri = format!("/api/v1/conversations/{conversation_id}/read-cursors");
    let advanced = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &read_cursor_uri,
            body: Some(json!({"sequence": 2})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(advanced.status, StatusCode::OK, "{:?}", advanced.json);
    assert_eq!(advanced.json["cursor"]["sequence"], 2);
    let visible_cursor = get(&app, &read_cursors_uri, Some(&alice)).await;
    assert_eq!(visible_cursor.status, StatusCode::OK);
    assert_eq!(visible_cursor.json["cursors"].as_array().unwrap().len(), 2);
    let bobby_id = get(&app, "/api/v1/auth/me", Some(&bobby)).await.json["user"]["id"].clone();
    assert!(
        visible_cursor.json["cursors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cursor| cursor["user_id"] == bobby_id && cursor["sequence"] == 2)
    );
    let regressed = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &read_cursor_uri,
            body: Some(json!({"sequence": 1})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(regressed.json["cursor"]["sequence"], 2);
    let beyond_latest = send(
        &app,
        Call {
            method: Method::PUT,
            uri: &read_cursor_uri,
            body: Some(json!({"sequence": 3})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(beyond_latest.status, StatusCode::UNPROCESSABLE_ENTITY);
    let hidden_cursors = get(&app, &read_cursors_uri, Some(&carol)).await;
    assert_eq!(hidden_cursors.status, StatusCode::NOT_FOUND);

    let page_one = get(&app, &format!("{send_uri}?limit=1"), Some(&bobby)).await;
    assert_eq!(page_one.status, StatusCode::OK);
    assert_eq!(page_one.json["messages"][0]["sequence"], 2);
    assert_eq!(page_one.json["next_before"], 2);
    let page_two = get(
        &app,
        &format!("{send_uri}?limit=1&before_sequence=2"),
        Some(&bobby),
    )
    .await;
    assert_eq!(page_two.status, StatusCode::OK);
    assert_eq!(page_two.json["messages"][0]["sequence"], 1);
    assert_eq!(page_two.json["messages"][0]["content"], "hello");
    let reconnect = get(
        &app,
        &format!("{send_uri}?after_sequence=1&limit=10"),
        Some(&bobby),
    )
    .await;
    assert_eq!(reconnect.status, StatusCode::OK);
    assert_eq!(reconnect.json["messages"].as_array().unwrap().len(), 1);
    assert_eq!(reconnect.json["messages"][0]["sequence"], 2);

    let message_id = first.json["message"]["id"].as_str().unwrap();
    let message_uri = format!("{send_uri}/{message_id}");
    let forbidden_edit = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &message_uri,
            body: Some(json!({"content":"intrusion"})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(forbidden_edit.status, StatusCode::NOT_FOUND);
    let edited = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &message_uri,
            body: Some(json!({"content":"hello edited"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(edited.status, StatusCode::OK, "{:?}", edited.json);
    assert_eq!(edited.json["message"]["content"], "hello edited");
    assert!(edited.json["message"]["edited_at"].is_string());
    let edited_again = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &message_uri,
            body: Some(json!({"content":"hello edited twice"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(
        edited_again.status,
        StatusCode::OK,
        "{:?}",
        edited_again.json
    );
    assert_eq!(
        edited_again.json["message"]["content"],
        "hello edited twice"
    );
    let deleted = send(
        &app,
        Call {
            method: Method::DELETE,
            uri: &message_uri,
            body: None,
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.json["message"]["content"], "[deleted]");
    assert!(deleted.json["message"]["deleted_at"].is_string());
    let edit_outbox_count: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox_events WHERE conversation_id = $1 AND event_type IN ('message.updated', 'message.deleted')")
        .bind(Uuid::parse_str(conversation_id).unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(edit_outbox_count, 3);

    let denied = send(
        &app,
        Call {
            method: Method::POST,
            uri: &send_uri,
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"intrusion"})),
            cookie: Some(&carol),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);
    assert_eq!(
        get(&app, &format!("{send_uri}?limit=10"), Some(&carol))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let outbox_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outbox_events WHERE conversation_id = $1")
            .bind(Uuid::parse_str(conversation_id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        outbox_count, 5,
        "message creation and updates create outbox records"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn message_replies_are_durable_conversation_scoped_and_idempotent(pool: PgPool) {
    let app = app(pool.clone());
    register(&app, "alice").await;
    register(&app, "bobby").await;
    register(&app, "carol").await;
    let alice = login_cookie(&app, "alice").await;
    let bobby = login_cookie(&app, "bobby").await;
    let carol = login_cookie(&app, "carol").await;
    let direct = send(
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
    let conversation_id = direct.json["conversation"]["id"].as_str().unwrap();
    let outsider_conversation = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"direct", "username":"carol"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let outsider_conversation_id = outsider_conversation.json["conversation"]["id"]
        .as_str()
        .unwrap();
    let root = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{conversation_id}/messages"),
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"root message"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let root_id = root.json["message"]["id"].as_str().unwrap();
    let other_root = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{conversation_id}/messages"),
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"another root"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let other_root_id = other_root.json["message"]["id"].as_str().unwrap();
    let foreign_root = send(
        &app,
        Call {
            method: Method::POST,
            uri: &format!("/api/v1/conversations/{outsider_conversation_id}/messages"),
            body: Some(json!({"client_message_id":Uuid::now_v7(), "content":"private root"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let reply_client_id = Uuid::now_v7();
    let reply_uri = format!("/api/v1/conversations/{conversation_id}/messages");
    let reply_body = json!({"client_message_id":reply_client_id, "reply_to_message_id":root_id, "content":"a reply"});
    let reply = send(
        &app,
        Call {
            method: Method::POST,
            uri: &reply_uri,
            body: Some(reply_body.clone()),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    assert_eq!(reply.json["message"]["reply_to_message_id"], root_id);

    let retry = send(
        &app,
        Call {
            method: Method::POST,
            uri: &reply_uri,
            body: Some(reply_body),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(retry.json["message"]["id"], reply.json["message"]["id"]);

    let conflicting_retry = send(
        &app,
        Call {
            method: Method::POST,
            uri: &reply_uri,
            body: Some(json!({"client_message_id":reply_client_id, "reply_to_message_id":other_root_id, "content":"a reply"})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(conflicting_retry.status, StatusCode::CONFLICT);
    assert_eq!(conflicting_retry.error_code(), "IDEMPOTENCY_CONFLICT");

    let foreign_target = send(
        &app,
        Call {
            method: Method::POST,
            uri: &reply_uri,
            body: Some(json!({"client_message_id":Uuid::now_v7(), "reply_to_message_id":foreign_root.json["message"]["id"], "content":"invalid cross-conversation reply"})),
            cookie: Some(&bobby),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(foreign_target.status, StatusCode::NOT_FOUND);

    let history = get(
        &app,
        &format!("/api/v1/conversations/{conversation_id}/messages?limit=10"),
        Some(&alice),
    )
    .await;
    assert!(
        history.json["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| {
                message["id"] == reply.json["message"]["id"]
                    && message["reply_to_message_id"] == root_id
            })
    );
    let persisted_reply: Option<Uuid> =
        sqlx::query_scalar("SELECT reply_to_message_id FROM messages WHERE id = $1")
            .bind(Uuid::parse_str(reply.json["message"]["id"].as_str().unwrap()).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted_reply, Some(Uuid::parse_str(root_id).unwrap()));
    let outbox_reply: Option<String> = sqlx::query_scalar(
        "SELECT payload->'payload'->>'reply_to_message_id' FROM outbox_events WHERE event_type = 'message.created' AND payload->'payload'->>'message_id' = $1",
    )
    .bind(reply.json["message"]["id"].as_str().unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(outbox_reply.as_deref(), Some(root_id));
    assert_eq!(
        get(&app, "/api/v1/auth/me", Some(&carol)).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn mentions_resolve_only_current_conversation_members_and_follow_edits(pool: PgPool) {
    let app = app(pool.clone());
    for name in ["alice", "bobby", "carol", "david"] {
        register(&app, name).await;
    }
    let alice = login_cookie(&app, "alice").await;
    let david = login_cookie(&app, "david").await;
    let group = send(
        &app,
        Call {
            method: Method::POST,
            uri: "/api/v1/conversations",
            body: Some(json!({"type":"group", "usernames":["bobby", "carol"]})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    let conversation_id = group.json["conversation"]["id"].as_str().unwrap();
    let david_id = get(&app, "/api/v1/auth/me", Some(&david)).await.json["user"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let members = get(
        &app,
        &format!("/api/v1/conversations/{conversation_id}/members"),
        Some(&alice),
    )
    .await;
    let id_for = |username: &str| {
        members.json["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["username"] == username)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let bobby_id = id_for("bobby");
    let carol_id = id_for("carol");
    let message_uri = format!("/api/v1/conversations/{conversation_id}/messages");
    let sent = send(
        &app,
        Call {
            method: Method::POST,
            uri: &message_uri,
            body: Some(json!({
                "client_message_id":Uuid::now_v7(),
                "content":"Hi @bobby and @CAROL; @david and @unknown. Email: mail@example.com"
            })),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.json);
    let mentions: Vec<_> = sent.json["message"]["mentioned_user_ids"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(mentions.len(), 2);
    assert!(mentions.contains(&bobby_id.as_str()));
    assert!(mentions.contains(&carol_id.as_str()));
    assert!(!mentions.contains(&david_id.as_str()));

    let message_id = sent.json["message"]["id"].as_str().unwrap();
    let outbox_mentions: Vec<Uuid> = sqlx::query_scalar(
        "SELECT ARRAY(SELECT jsonb_array_elements_text(payload->'payload'->'mentioned_user_ids')::uuid) FROM outbox_events WHERE payload->'payload'->>'message_id' = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let outbox_mentions: Vec<String> = outbox_mentions.iter().map(Uuid::to_string).collect();
    assert_eq!(outbox_mentions.len(), 2);
    assert!(outbox_mentions.contains(&bobby_id));
    assert!(outbox_mentions.contains(&carol_id));
    let edit = send(
        &app,
        Call {
            method: Method::PATCH,
            uri: &format!("{message_uri}/{message_id}"),
            body: Some(json!({"content":"Now only @bobby"})),
            cookie: Some(&alice),
            origin: Some(ORIGIN),
        },
    )
    .await;
    assert_eq!(edit.status, StatusCode::OK, "{:?}", edit.json);
    assert_eq!(
        edit.json["message"]["mentioned_user_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(edit.json["message"]["mentioned_user_ids"][0], bobby_id);

    let history = get(&app, &format!("{message_uri}?limit=10"), Some(&alice)).await;
    assert_eq!(
        history.json["messages"][0]["mentioned_user_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
