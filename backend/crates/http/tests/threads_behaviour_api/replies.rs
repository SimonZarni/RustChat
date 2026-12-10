//! Thread replies and channel rules.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn replies_are_scoped_to_one_top_level_root_in_the_same_channel(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = w.send(&w.alice, "reply", Some(&root)).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // A reply cannot itself be a root: no nesting.
    let nested = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"nested","thread_root_id":reply})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(nested.status, StatusCode::NOT_FOUND);

    // A root from another channel is not usable (no cross-conversation reply).
    let other = call(
        &w.app,
        Method::POST,
        &format!("/api/v1/communities/{}/channels", w.community),
        Some(json!({"name":"other"})),
        Some(&w.owner),
    )
    .await;
    let other_conversation = other.json["channel"]["conversation_id"].as_str().unwrap();
    let crossed = call(
        &w.app,
        Method::POST,
        &format!("/api/v1/conversations/{other_conversation}/messages"),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"crossed","thread_root_id":root})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(crossed.status, StatusCode::NOT_FOUND);
    // ... and the thread cannot be read through the other conversation either.
    let read = call(
        &w.app,
        Method::GET,
        &format!("/api/v1/conversations/{other_conversation}/messages/{root}/thread"),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);

    // A random root, and someone outside the community, get the same answer.
    for (who, id) in [
        (&w.alice, Uuid::now_v7().to_string()),
        (&w.outsider, root.clone()),
    ] {
        let denied = call(
            &w.app,
            Method::POST,
            &w.messages(),
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"x","thread_root_id":id})),
            Some(who),
        )
        .await;
        assert_eq!(denied.status, StatusCode::NOT_FOUND, "{id}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn direct_conversations_support_threads_for_members(pool: PgPool) {
    let w = world(pool).await;
    let direct = call(
        &w.app,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"bob"})),
        Some(&w.alice),
    )
    .await;
    let conversation = direct.json["conversation"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/messages");
    let root = call(
        &w.app,
        Method::POST,
        &path,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"hello"})),
        Some(&w.alice),
    )
    .await
    .json["message"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = call(
        &w.app,
        Method::POST,
        &path,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"x","thread_root_id":root})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let list = call(
        &w.app,
        Method::GET,
        "/api/v1/conversations",
        None,
        Some(&w.bob),
    )
    .await;
    let item = list.json["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == conversation)
        .unwrap();
    assert_eq!(item["unread_count"], 1);
    assert_eq!(item["last_message"]["text"], "hello");
    let not_a_channel = call(&w.app, Method::POST, &path, Some(json!({"client_message_id":Uuid::now_v7(), "content":"invalid crosspost", "thread_root_id":root, "also_in_channel":true})), Some(&w.alice)).await;
    assert_eq!(not_a_channel.status, StatusCode::NOT_FOUND);
    let inbox = call(&w.app, Method::GET, "/api/v1/threads", None, Some(&w.bob)).await;
    let inbox_item = inbox.json["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["root_id"] == root)
        .unwrap();
    assert_eq!(inbox_item["conversation_name"], "alice");
    assert!(inbox_item["community_id"].is_null());
    let thread = call(
        &w.app,
        Method::GET,
        &format!("{path}/{root}/thread"),
        None,
        Some(&w.alice),
    )
    .await;
    assert_eq!(thread.status, StatusCode::OK);
    assert_eq!(thread.json["replies"].as_array().unwrap().len(), 1);
    let denied = call(
        &w.app,
        Method::GET,
        &format!("{path}/{root}/thread"),
        None,
        Some(&w.outsider),
    )
    .await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);
    assert!(
        w.kinds(&w.bob)
            .await
            .iter()
            .any(|kind| kind == "thread_reply")
    );
    let reply = call(
        &w.app,
        Method::POST,
        &path,
        Some(
            json!({"client_message_id":Uuid::now_v7(),"content":"bob reply","thread_root_id":root}),
        ),
        Some(&w.bob),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert!(
        w.kinds(&w.alice)
            .await
            .iter()
            .any(|kind| kind == "thread_reply")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn reply_counts_follow_sends_edits_and_deletes_and_replies_page(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let first = w.send(&w.alice, "first", Some(&root)).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let second = w.send(&w.bob, "second", Some(&root)).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.send(&w.alice, "third", Some(&root)).await;

    let history = w.history(&w.owner).await;
    let messages = history["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "replies stay out of the channel history");
    assert_eq!(messages[0]["reply_count"], 3);
    assert!(messages[0]["last_reply_at"].is_string());

    // Newest first, bounded pages with a cursor.
    let thread = format!("{}/{root}/thread", w.messages());
    let page = call(
        &w.app,
        Method::GET,
        &format!("{thread}?limit=2"),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page.json["replies"].as_array().unwrap().len(), 2);
    let cursor = page.json["next_before"]
        .as_i64()
        .expect("more replies remain");
    let rest = call(
        &w.app,
        Method::GET,
        &format!("{thread}?limit=2&before_sequence={cursor}"),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(rest.json["replies"].as_array().unwrap().len(), 1);
    assert!(rest.json["next_before"].is_null());

    // Editing a reply does not change the count; deleting one lowers it.
    let edit = call(
        &w.app,
        Method::PATCH,
        &format!("{}/{first}", w.messages()),
        Some(json!({"content":"first, edited"})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(edit.status, StatusCode::OK, "{:?}", edit.json);
    assert_eq!(w.history(&w.owner).await["messages"][0]["reply_count"], 3);
    let deleted = call(
        &w.app,
        Method::DELETE,
        &format!("{}/{second}", w.messages()),
        None,
        Some(&w.bob),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK, "{:?}", deleted.json);
    assert_eq!(w.history(&w.owner).await["messages"][0]["reply_count"], 2);

    // Strangers cannot delete someone else's reply; the count stays.
    let denied = call(
        &w.app,
        Method::DELETE,
        &format!("{}/{first}", w.messages()),
        None,
        Some(&w.bob),
    )
    .await;
    assert_ne!(denied.status, StatusCode::OK);
    assert_eq!(w.history(&w.owner).await["messages"][0]["reply_count"], 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn slow_mode_and_webhooks_follow_the_channel_rules(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let slow = call(
        &w.app,
        Method::PUT,
        &format!(
            "/api/v1/communities/{}/channels/{}/slow-mode",
            w.community, w.channel
        ),
        Some(json!({"seconds":60})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(slow.status, StatusCode::NO_CONTENT, "{:?}", slow.json);
    w.send(&w.alice, "one", Some(&root)).await;
    let again = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"two","thread_root_id":root})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(
        again.status,
        StatusCode::TOO_MANY_REQUESTS,
        "slow mode must also limit thread replies"
    );

    // Webhooks post top-level messages only; the field is not accepted.
    let hook = call(
        &w.app,
        Method::POST,
        &format!(
            "/api/v1/communities/{}/channels/{}/webhooks",
            w.community, w.channel
        ),
        Some(json!({"name":"ci"})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(hook.status, StatusCode::CREATED);
    let url = hook.json["url_path"].as_str().unwrap();
    let posted = call(
        &w.app,
        Method::POST,
        url,
        Some(json!({"content":"nope","thread_root_id":root})),
        None,
    )
    .await;
    assert!(posted.status.is_client_error(), "got {}", posted.status);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn group_threads_allow_members_but_not_outsiders(pool: PgPool) {
    let w = world(pool).await;
    let group = call(
        &w.app,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group", "usernames":["alice", "bob"]})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED);
    let conversation = group.json["conversation"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/messages");
    let root = call(
        &w.app,
        Method::POST,
        &path,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"group root"})),
        Some(&w.owner),
    )
    .await
    .json["message"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = call(&w.app, Method::POST, &path, Some(json!({"client_message_id":Uuid::now_v7(),"content":"group reply","thread_root_id":root})), Some(&w.alice)).await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let thread = format!("{path}/{root}/thread");
    assert_eq!(
        call(&w.app, Method::GET, &thread, None, Some(&w.bob))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        call(&w.app, Method::GET, &thread, None, Some(&w.outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert!(
        w.kinds(&w.owner)
            .await
            .iter()
            .any(|kind| kind == "thread_reply")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn thread_reply_can_also_appear_in_channel_as_one_message(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let client = Uuid::now_v7();
    let body = json!({"client_message_id":client,"content":"shared update","thread_root_id":root,"also_in_channel":true});
    let sent = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(body.clone()),
        Some(&w.alice),
    )
    .await;
    assert_eq!(sent.status, StatusCode::CREATED);
    assert_eq!(sent.json["message"]["also_in_channel"], true);
    let id = sent.json["message"]["id"].as_str().unwrap();
    let mut different = body.clone();
    different["also_in_channel"] = json!(false);
    let conflict = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(different),
        Some(&w.alice),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    let invalid = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(
            json!({"client_message_id":Uuid::now_v7(),"content":"invalid", "also_in_channel":true}),
        ),
        Some(&w.alice),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    let retry = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(body),
        Some(&w.alice),
    )
    .await;
    assert_eq!(retry.json["message"]["id"], id);
    let history = w.history(&w.owner).await;
    assert!(
        history["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == id)
    );
    let thread = call(
        &w.app,
        Method::GET,
        &format!("{}/{root}/thread", w.messages()),
        None,
        Some(&w.owner),
    )
    .await;
    assert!(
        thread.json["replies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == id)
    );
    assert_eq!(thread.json["root"]["reply_count"], 1);
    let update = call(
        &w.app,
        Method::PATCH,
        &format!("{}/{id}", w.messages()),
        Some(json!({"content":"edited update"})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(update.status, StatusCode::OK);
    assert!(
        w.history(&w.owner).await["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == id && m["content"] == "edited update")
    );
    let deleted = call(
        &w.app,
        Method::DELETE,
        &format!("{}/{id}", w.messages()),
        None,
        Some(&w.alice),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK);
    let thread = call(
        &w.app,
        Method::GET,
        &format!("{}/{root}/thread", w.messages()),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(thread.json["root"]["reply_count"], 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_edit_and_delete_do_not_break_normal_messaging(pool: PgPool) {
    let w = world(pool.clone()).await;
    let other = app(pool, Options::default());
    let id = w.send(&w.alice, "before", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("{}/{id}", w.messages());
    let (edit, delete) = tokio::join!(
        call(
            &w.app,
            Method::PATCH,
            &path,
            Some(json!({"content":"after"})),
            Some(&w.alice)
        ),
        call(&other, Method::DELETE, &path, None, Some(&w.alice))
    );
    assert!(
        edit.status == StatusCode::OK || edit.status == StatusCode::NOT_FOUND,
        "{}",
        edit.status
    );
    assert_eq!(delete.status, StatusCode::OK);
}
