//! Sending messages, replies and mentions.

mod replies;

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
