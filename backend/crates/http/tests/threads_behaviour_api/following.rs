//! Following, unread state, the inbox and search.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn thread_replies_notify_only_followers_and_respect_mutes_and_blocks(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Alice replies: the root author follows and is notified; Alice is not.
    w.send(&w.alice, "first", Some(&root)).await;
    assert_eq!(w.kinds(&w.owner).await, vec!["thread_reply"]);
    let inbox = call(
        &w.app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&w.owner),
    )
    .await;
    let item = inbox.json["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "thread_reply")
        .unwrap();
    assert_eq!(
        item["thread_root_id"], root,
        "the inbox says which thread to open"
    );
    assert!(w.kinds(&w.alice).await.is_empty());
    // Bob has not joined the thread, so a thread reply does not reach him.
    assert!(
        !w.kinds(&w.bob)
            .await
            .iter()
            .any(|kind| kind == "thread_reply")
    );

    // Bob is mentioned in a reply: he follows and gets a thread notification,
    // not a channel mention.
    w.send(&w.alice, "ping @bob", Some(&root)).await;
    assert_eq!(w.kinds(&w.bob).await, vec!["thread_reply"]);

    // The next reply by the owner reaches both other followers.
    w.send(&w.owner, "second", Some(&root)).await;
    assert_eq!(w.kinds(&w.alice).await, vec!["thread_reply"]);
    assert_eq!(w.kinds(&w.bob).await.len(), 2);

    // A muted channel is respected.
    let prefs = format!(
        "/api/v1/conversations/{}/notification-preferences",
        w.conversation
    );
    let muted = call(
        &w.app,
        Method::PUT,
        &prefs,
        Some(json!({"messages_enabled":true,"mentions_enabled":true,"muted":true,"muted_until":null})),
        Some(&w.bob),
    )
    .await;
    assert_eq!(muted.status, StatusCode::OK);
    w.send(&w.owner, "third", Some(&root)).await;
    assert_eq!(
        w.kinds(&w.bob).await.len(),
        2,
        "muted members get nothing new"
    );

    // A blocked author is not notified about the blocker's... and the blocker
    // does not hear from the author.
    let block = call(
        &w.app,
        Method::POST,
        "/api/v1/blocks",
        Some(json!({"username":"alice"})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(block.status, StatusCode::NO_CONTENT);
    let before = w.kinds(&w.owner).await.len();
    w.send(&w.alice, "after block", Some(&root)).await;
    assert_eq!(w.kinds(&w.owner).await.len(), before);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn thread_unread_state_is_per_user_and_separate_from_the_channel_cursor(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.send(&w.alice, "one", Some(&root)).await;
    let last = w.send(&w.alice, "two", Some(&root)).await["sequence"]
        .as_i64()
        .unwrap();

    // The root author follows the thread and has two unread replies; people
    // who never joined the thread have nothing to read.
    let owner_view = w.history(&w.owner).await;
    assert_eq!(owner_view["thread_unread"][&root], 2);
    let thread_path = format!("{}/{root}/thread", w.messages());
    let thread = call(&w.app, Method::GET, &thread_path, None, Some(&w.owner)).await;
    assert_eq!(thread.json["unread_count"], 2);
    let stranger = call(&w.app, Method::GET, &thread_path, None, Some(&w.bob)).await;
    assert_eq!(stranger.json["unread_count"], 0);
    assert!(
        w.history(&w.bob).await["thread_unread"]
            .as_object()
            .unwrap()
            .is_empty()
    );

    // The author of the replies has read their own.
    assert!(
        w.history(&w.alice).await["thread_unread"]
            .as_object()
            .unwrap()
            .is_empty()
    );

    // Reading the thread clears it for the owner only.
    let read = call(
        &w.app,
        Method::PUT,
        &format!("{}/{root}/thread/read", w.messages()),
        Some(json!({"sequence":last})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.json);
    assert!(
        w.history(&w.owner).await["thread_unread"]
            .as_object()
            .unwrap()
            .is_empty()
    );

    // A new reply makes it unread again.
    w.send(&w.alice, "three", Some(&root)).await;
    assert_eq!(w.history(&w.owner).await["thread_unread"][&root], 1);

    // Someone outside the channel cannot mark or read it.
    let denied = call(
        &w.app,
        Method::PUT,
        &format!("{}/{root}/thread/read", w.messages()),
        Some(json!({"sequence":1})),
        Some(&w.outsider),
    )
    .await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);
    let negative = call(
        &w.app,
        Method::PUT,
        &format!("{}/{root}/thread/read", w.messages()),
        Some(json!({"sequence":-1})),
        Some(&w.owner),
    )
    .await;
    assert!(negative.status.is_client_error());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn search_results_identify_the_thread_and_the_realtime_payload_carries_it(pool: PgPool) {
    let w = world(pool.clone()).await;
    let root = w.send(&w.owner, "unrelated words", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = w
        .send(&w.alice, "needlefind inside a thread", Some(&root))
        .await;
    let reply_id = reply["id"].as_str().unwrap().to_owned();
    w.send(&w.alice, "needlefind at top level", None).await;

    let found = call(
        &w.app,
        Method::GET,
        "/api/v1/search/messages?q=needlefind",
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{:?}", found.json);
    let results = found.json["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    let in_thread = results
        .iter()
        .find(|hit| hit["message_id"] == reply_id)
        .unwrap();
    assert_eq!(in_thread["thread_root_id"], root);
    let top = results
        .iter()
        .find(|hit| hit["message_id"] != reply_id)
        .unwrap();
    assert!(top["thread_root_id"].is_null());

    // Someone outside the channel finds nothing.
    let hidden = call(
        &w.app,
        Method::GET,
        "/api/v1/search/messages?q=needlefind",
        None,
        Some(&w.outsider),
    )
    .await;
    assert!(hidden.json["results"].as_array().unwrap().is_empty());

    let payload: Value = sqlx::query_scalar(
        "SELECT payload FROM outbox_events WHERE event_type = 'message.created' AND id = $1",
    )
    .bind(Uuid::parse_str(&reply_id).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(payload["payload"]["thread_root_id"], root);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn explicit_follow_choice_survives_replies_and_enforces_membership(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("{}/{root}/thread", w.messages());
    let follow = format!("{path}/follow");
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &follow,
            Some(json!({"following":true})),
            Some(&w.outsider)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &follow,
            Some(json!({"following":true})),
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&w.app, Method::GET, &path, None, Some(&w.bob))
            .await
            .json["following"],
        true
    );
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &follow,
            Some(json!({"following":false})),
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    w.send(&w.bob, "reply after unfollow", Some(&root)).await;
    w.send(&w.alice, "another reply", Some(&root)).await;
    assert_eq!(
        call(&w.app, Method::GET, &path, None, Some(&w.bob))
            .await
            .json["following"],
        false
    );
    assert!(
        !w.kinds(&w.bob)
            .await
            .iter()
            .any(|kind| kind == "thread_reply")
    );
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &follow,
            Some(json!({"following":true})),
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    w.send(&w.alice, "after refollow", Some(&root)).await;
    assert!(
        w.kinds(&w.bob)
            .await
            .iter()
            .any(|kind| kind == "thread_reply")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn search_filters_threads_and_specific_root_without_leaking_access(pool: PgPool) {
    let w = world(pool).await;
    let root = w.send(&w.owner, "needle root", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = w.send(&w.alice, "needle reply", Some(&root)).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for (filter, expected) in [
        ("thread=only", &reply),
        ("thread=exclude", &root),
        ("", &root),
    ] {
        let response = call(
            &w.app,
            Method::GET,
            &format!("/api/v1/search/messages?q=needle&{filter}"),
            None,
            Some(&w.owner),
        )
        .await;
        assert_eq!(response.status, StatusCode::OK);
        assert!(
            response.json["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|hit| hit["message_id"] == *expected)
        );
        if !filter.is_empty() {
            assert_eq!(response.json["results"].as_array().unwrap().len(), 1);
        }
    }
    let path = format!("/api/v1/search/messages?q=needle&thread_root_id={root}");
    assert_eq!(
        call(&w.app, Method::GET, &path, None, Some(&w.owner))
            .await
            .json["results"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        call(&w.app, Method::GET, &path, None, Some(&w.outsider))
            .await
            .json["results"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        call(
            &w.app,
            Method::GET,
            &format!("{path}&thread=exclude"),
            None,
            Some(&w.owner)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn followed_threads_inbox_pages_unread_first_and_hides_lost_access(pool: PgPool) {
    let w = world(pool.clone()).await;
    let mut roots = Vec::new();
    for text in ["first root", "second root", "third root"] {
        let root = w.send(&w.owner, text, None).await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let follow = format!("{}/{root}/thread/follow", w.messages());
        assert_eq!(
            call(
                &w.app,
                Method::PUT,
                &follow,
                Some(json!({"following":true})),
                Some(&w.bob)
            )
            .await
            .status,
            StatusCode::NO_CONTENT
        );
        roots.push(root);
    }
    let reply = w.send(&w.alice, "reply", Some(&roots[0])).await;
    let first = call(
        &w.app,
        Method::GET,
        "/api/v1/threads?limit=1",
        None,
        Some(&w.bob),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{:?}", first.json);
    assert_eq!(first.json["threads"][0]["root_id"], roots[0]);
    assert_eq!(first.json["threads"][0]["unread_count"], 1);
    assert_eq!(first.json["threads"][0]["preview"], "first root");
    assert_eq!(first.json["threads"][0]["community_id"], w.community);
    let cursor = first.json["next_cursor"].as_str().unwrap();
    let second = call(
        &w.app,
        Method::GET,
        &format!("/api/v1/threads?limit=2&before={cursor}"),
        None,
        Some(&w.bob),
    )
    .await;
    assert_eq!(second.json["threads"].as_array().unwrap().len(), 2);
    assert!(
        second.json["threads"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["unread_count"] == 0)
    );
    assert_eq!(
        call(
            &w.app,
            Method::GET,
            "/api/v1/threads?before=invalid",
            None,
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
    let read = format!("{}/{}/thread/read", w.messages(), roots[0]);
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &read,
            Some(json!({"sequence":reply["sequence"]})),
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::OK
    );
    let refreshed = call(&w.app, Method::GET, "/api/v1/threads", None, Some(&w.bob)).await;
    assert!(
        refreshed.json["threads"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["unread_count"] == 0)
    );
    let unfollow = format!("{}/{}/thread/follow", w.messages(), roots[0]);
    call(
        &w.app,
        Method::PUT,
        &unfollow,
        Some(json!({"following":false})),
        Some(&w.bob),
    )
    .await;
    let refreshed = call(&w.app, Method::GET, "/api/v1/threads", None, Some(&w.bob)).await;
    assert_eq!(refreshed.json["threads"].as_array().unwrap().len(), 2);
    assert_eq!(
        call(
            &w.app,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"owner"})),
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let blocked = call(&w.app, Method::GET, "/api/v1/threads", None, Some(&w.bob)).await;
    assert!(
        blocked.json["threads"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["preview"] == "Message unavailable")
    );
    sqlx::query("INSERT INTO channel_role_overrides(channel_id, role_id, allow_permissions, deny_permissions) SELECT $1, r.id, 0, 129 FROM community_roles r WHERE r.community_id=$2 AND r.position=0")
        .bind(Uuid::parse_str(&w.channel).unwrap()).bind(Uuid::parse_str(&w.community).unwrap()).execute(&pool).await.unwrap();
    let restricted = call(&w.app, Method::GET, "/api/v1/threads", None, Some(&w.bob)).await;
    assert_eq!(restricted.json["threads"].as_array().unwrap().len(), 0);
    sqlx::query("DELETE FROM channel_role_overrides WHERE channel_id=$1")
        .bind(Uuid::parse_str(&w.channel).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM conversation_members WHERE conversation_id=$1 AND user_id=(SELECT id FROM users WHERE username='bob')").bind(Uuid::parse_str(&w.conversation).unwrap()).execute(&pool).await.unwrap();
    let hidden = call(&w.app, Method::GET, "/api/v1/threads", None, Some(&w.bob)).await;
    assert_eq!(hidden.json["threads"].as_array().unwrap().len(), 0);
}
