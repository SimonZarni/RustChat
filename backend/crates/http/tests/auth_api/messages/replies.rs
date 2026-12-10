//! Replies and mentions.

use super::*;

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
