//! Thread behaviour beyond the basic round trip: scope and IDOR checks,
//! reply counts, paging, notifications, per-thread unread state, search and
//! the realtime payload.

mod common;

use axum::{Router, http::Method, http::StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct World {
    app: Router,
    owner: String,
    alice: String,
    bob: String,
    outsider: String,
    community: String,
    channel: String,
    conversation: String,
}

async fn world(pool: PgPool) -> World {
    let app = app(pool, Options::default());
    for name in ["owner", "alice", "bob", "outsider"] {
        register(&app, name).await;
    }
    let owner = sign_in_existing(&app, "owner").await;
    let alice = sign_in_existing(&app, "alice").await;
    let bob = sign_in_existing(&app, "bob").await;
    let outsider = sign_in_existing(&app, "outsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Threads"})),
        Some(&owner),
    )
    .await
    .json["community"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    for member in [&alice, &bob] {
        let joined = call(
            &app,
            Method::POST,
            "/api/v1/communities/join",
            Some(json!({"invite_code":invite.json["invite_code"]})),
            Some(member),
        )
        .await;
        assert_eq!(joined.status, StatusCode::OK);
    }
    let channel = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"general"})),
        Some(&owner),
    )
    .await;
    World {
        community,
        channel: channel.json["channel"]["id"].as_str().unwrap().to_owned(),
        conversation: channel.json["channel"]["conversation_id"]
            .as_str()
            .unwrap()
            .to_owned(),
        app,
        owner,
        alice,
        bob,
        outsider,
    }
}

impl World {
    fn messages(&self) -> String {
        format!("/api/v1/conversations/{}/messages", self.conversation)
    }

    async fn send(&self, who: &str, content: &str, root: Option<&str>) -> Value {
        let mut body = json!({"client_message_id":Uuid::now_v7(),"content":content});
        if let Some(root) = root {
            body["thread_root_id"] = json!(root);
        }
        let reply = call(
            &self.app,
            Method::POST,
            &self.messages(),
            Some(body),
            Some(who),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
        reply.json["message"].clone()
    }

    async fn kinds(&self, who: &str) -> Vec<String> {
        let inbox = call(
            &self.app,
            Method::GET,
            "/api/v1/notifications",
            None,
            Some(who),
        )
        .await;
        inbox.json["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["kind"].as_str().unwrap().to_owned())
            // Community join events are unrelated noise here.
            .filter(|kind| kind != "community_event")
            .collect()
    }

    async fn history(&self, who: &str) -> Value {
        call(&self.app, Method::GET, &self.messages(), None, Some(who))
            .await
            .json
    }
}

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

#[sqlx::test(migrator = "MIGRATOR")]
async fn spam_controls_are_configurable_atomic_and_audited(pool: PgPool) {
    let w = world(pool.clone()).await;
    let other_app = app(pool.clone(), Options::default());
    let settings = format!("/api/v1/communities/{}/spam-settings", w.community);
    let config = json!({"message_limit": 5, "new_member_limit": 1, "new_member_hours": 24, "mention_limit": 1, "duplicate_limit": 1});
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &settings,
            Some(config.clone()),
            Some(&w.bob)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&w.app, Method::PUT, &settings, Some(config), Some(&w.owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&w.app, Method::GET, &settings, None, Some(&w.bob))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let invalid = json!({"message_limit": 2, "new_member_limit": 3, "new_member_hours": 24, "mention_limit": 1, "duplicate_limit": 1});
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &settings,
            Some(invalid),
            Some(&w.owner)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let loaded = call(&w.app, Method::GET, &settings, None, Some(&w.owner)).await;
    assert_eq!(loaded.json["new_member_limit"], 1);
    sqlx::query("UPDATE community_members SET joined_at=now()-interval '25 hours' WHERE community_id=$1 AND user_id=(SELECT id FROM users WHERE username='owner')").bind(Uuid::parse_str(&w.community).unwrap()).execute(&pool).await.unwrap();
    w.send(&w.owner, "established member one", None).await;
    w.send(&w.owner, "established member two", None).await;
    let channel = call(
        &w.app,
        Method::POST,
        &format!("/api/v1/communities/{}/channels", w.community),
        Some(json!({"name":"second"})),
        Some(&w.owner),
    )
    .await;
    let second = format!(
        "/api/v1/conversations/{}/messages",
        channel.json["channel"]["conversation_id"].as_str().unwrap()
    );
    let key = Uuid::now_v7();
    let body = json!({"client_message_id":key,"content":"first"});
    let first_path = w.messages();
    let second_body = json!({"client_message_id":Uuid::now_v7(),"content":"other"});
    let (one, two) = tokio::join!(
        call(
            &w.app,
            Method::POST,
            &first_path,
            Some(body.clone()),
            Some(&w.alice)
        ),
        call(
            &other_app,
            Method::POST,
            &second,
            Some(second_body.clone()),
            Some(&w.alice)
        )
    );
    let statuses = [one.status, two.status];
    assert!(statuses.contains(&StatusCode::CREATED), "{statuses:?}");
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "{statuses:?}"
    );
    if one.status == StatusCode::CREATED {
        let retry = call(
            &w.app,
            Method::POST,
            &w.messages(),
            Some(body),
            Some(&w.alice),
        )
        .await;
        assert_eq!(retry.status, StatusCode::CREATED);
        assert_eq!(retry.json["message"]["id"], one.json["message"]["id"]);
    } else {
        let retry = call(
            &other_app,
            Method::POST,
            &second,
            Some(second_body),
            Some(&w.alice),
        )
        .await;
        assert_eq!(retry.status, StatusCode::CREATED);
        assert_eq!(retry.json["message"]["id"], two.json["message"]["id"]);
    }
    for _ in 0..2 {
        let blocked = call(
            &w.app,
            Method::POST,
            &first_path,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"private blocked content"})),
            Some(&w.alice),
        )
        .await;
        assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    }
    let audit = call(
        &w.app,
        Method::GET,
        &format!("/api/v1/communities/{}/audit", w.community),
        None,
        Some(&w.owner),
    )
    .await;
    assert!(
        audit.json["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event_type"] == "spam.message_blocked")
    );
    assert!(!audit.json.to_string().contains("first"));
    assert!(!audit.json.to_string().contains("private blocked content"));
    assert!(
        audit.json["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event_type"] == "spam.message_blocked"
                && e["details"]["count"].as_i64().unwrap_or(0) >= 2
                && e["details"]["last_blocked_at"].is_string())
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn spam_controls_block_mentions_edits_and_duplicate_messages(pool: PgPool) {
    let w = world(pool).await;
    let settings = format!("/api/v1/communities/{}/spam-settings", w.community);
    let config = json!({"message_limit":0,"new_member_limit":0,"new_member_hours":24,"mention_limit":1,"duplicate_limit":1});
    assert_eq!(
        call(&w.app, Method::PUT, &settings, Some(config), Some(&w.owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let root = w.send(&w.owner, "hello", None).await;
    w.send(&w.owner, "hello @alice", None).await;
    let duplicate = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":" HELLO "})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(duplicate.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(duplicate.code(), "SPAM_BLOCKED");
    let mentions = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"@alice @bob"})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(mentions.status, StatusCode::TOO_MANY_REQUESTS);
    let edit = call(
        &w.app,
        Method::PATCH,
        &format!("{}/{}", w.messages(), root["id"].as_str().unwrap()),
        Some(json!({"content":"@alice @bob"})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(edit.status, StatusCode::TOO_MANY_REQUESTS);
    let history = w.history(&w.owner).await;
    assert!(
        history["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "hello")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn duplicate_edits_preserve_history_privacy_and_expire(pool: PgPool) {
    let w = world(pool.clone()).await;
    let settings = format!("/api/v1/communities/{}/spam-settings", w.community);
    let config = json!({"message_limit":0,"new_member_limit":0,"new_member_hours":24,"mention_limit":0,"duplicate_limit":1});
    assert_eq!(
        call(&w.app, Method::PUT, &settings, Some(config), Some(&w.owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let first = w.send(&w.alice, "one", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let second = w.send(&w.alice, "two", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let first_path = format!("{}/{first}", w.messages());
    let second_path = format!("{}/{second}", w.messages());
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &first_path,
            Some(json!({"content":"private repeated text"})),
            Some(&w.alice)
        )
        .await
        .status,
        StatusCode::OK
    );
    let first_time: time::OffsetDateTime = sqlx::query_scalar(
        "SELECT observed_at FROM community_spam_edit_history WHERE message_id=$1",
    )
    .bind(Uuid::parse_str(&first).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &first_path,
            Some(json!({"content":" PRIVATE REPEATED TEXT "})),
            Some(&w.alice)
        )
        .await
        .status,
        StatusCode::OK
    );
    let second_time: time::OffsetDateTime = sqlx::query_scalar(
        "SELECT observed_at FROM community_spam_edit_history WHERE message_id=$1",
    )
    .bind(Uuid::parse_str(&first).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        first_time, second_time,
        "unchanged normalized content must not refresh the window"
    );
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &first_path,
            Some(json!({"content":"another version"})),
            Some(&w.alice)
        )
        .await
        .status,
        StatusCode::OK
    );
    let blocked = call(
        &w.app,
        Method::PATCH,
        &second_path,
        Some(json!({"content":"private repeated text"})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(blocked.code(), "SPAM_BLOCKED");
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &second_path,
            Some(json!({"content":"private repeated text"})),
            Some(&w.outsider)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let sent = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"private repeated text"})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(sent.status, StatusCode::TOO_MANY_REQUESTS);
    let history = w.history(&w.alice).await;
    assert!(
        history["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == second && m["content"] == "two")
    );
    let audit = call(
        &w.app,
        Method::GET,
        &format!("/api/v1/communities/{}/audit", w.community),
        None,
        Some(&w.owner),
    )
    .await;
    assert!(
        audit.json["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event_type"] == "spam.message_blocked")
    );
    assert!(!audit.json.to_string().contains("private repeated text"));
    sqlx::query("UPDATE community_spam_edit_history SET observed_at=clock_timestamp()-interval '61 seconds'").execute(&pool).await.unwrap();
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &second_path,
            Some(json!({"content":"private repeated text"})),
            Some(&w.alice)
        )
        .await
        .status,
        StatusCode::OK
    );
    let cleanup = rustchat_infrastructure::postgres::PgMessageRepository::new(pool.clone());
    assert_eq!(cleanup.cleanup_expired_spam_edits().await.unwrap(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn duplicate_edits_are_serialized_across_instances_and_channels(pool: PgPool) {
    let w = world(pool.clone()).await;
    let other = app(pool, Options::default());
    let settings = format!("/api/v1/communities/{}/spam-settings", w.community);
    let config = json!({"message_limit":0,"new_member_limit":0,"new_member_hours":24,"mention_limit":0,"duplicate_limit":1});
    assert_eq!(
        call(&w.app, Method::PUT, &settings, Some(config), Some(&w.owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let first = w.send(&w.alice, "first distinct", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let channel = call(
        &w.app,
        Method::POST,
        &format!("/api/v1/communities/{}/channels", w.community),
        Some(json!({"name":"other"})),
        Some(&w.owner),
    )
    .await;
    let path = format!(
        "/api/v1/conversations/{}/messages",
        channel.json["channel"]["conversation_id"].as_str().unwrap()
    );
    let second = call(
        &w.app,
        Method::POST,
        &path,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"second distinct"})),
        Some(&w.alice),
    )
    .await
    .json["message"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let first_path = format!("{}/{first}", w.messages());
    let second_path = format!("{path}/{second}");
    let (one, two) = tokio::join!(
        call(
            &w.app,
            Method::PATCH,
            &first_path,
            Some(json!({"content":"repeated across channels"})),
            Some(&w.alice)
        ),
        call(
            &other,
            Method::PATCH,
            &second_path,
            Some(json!({"content":"repeated across channels"})),
            Some(&w.alice)
        )
    );
    let statuses = [one.status, two.status];
    assert!(statuses.contains(&StatusCode::OK), "{statuses:?}");
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "{statuses:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn duplicate_limit_counts_each_message_once_across_send_and_edit_history(pool: PgPool) {
    let w = world(pool).await;
    let settings = format!("/api/v1/communities/{}/spam-settings", w.community);
    let config = json!({"message_limit":0,"new_member_limit":0,"new_member_hours":24,"mention_limit":0,"duplicate_limit":2});
    assert_eq!(
        call(&w.app, Method::PUT, &settings, Some(config), Some(&w.owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let first = w.send(&w.alice, "same", None).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("{}/{first}", w.messages());
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &path,
            Some(json!({"content":"different"})),
            Some(&w.alice)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &w.app,
            Method::PATCH,
            &path,
            Some(json!({"content":"same"})),
            Some(&w.alice)
        )
        .await
        .status,
        StatusCode::OK
    );
    let second = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":" SAME "})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED);
    let third = call(
        &w.app,
        Method::POST,
        &w.messages(),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"same"})),
        Some(&w.alice),
    )
    .await;
    assert_eq!(third.status, StatusCode::TOO_MANY_REQUESTS);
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
