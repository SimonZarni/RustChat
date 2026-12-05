mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn drafts_are_private_scoped_compare_and_swap_and_idempotent(pool: PgPool) {
    let first = app(pool.clone(), Options::default());
    let second = app(pool, Options::default());
    let alice = sign_in(&first, "draftalice").await;
    let bob = sign_in(&first, "draftbob").await;
    let stranger = sign_in(&first, "draftstranger").await;
    let created = call(
        &first,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"draftbob"})),
        Some(&alice),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/draft");
    assert_eq!(
        call(
            &first,
            Method::GET,
            &format!("{path}?user_id={}", Uuid::now_v7()),
            None,
            Some(&alice)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&first, Method::PUT, &path, Some(json!({"user_id":Uuid::now_v7(),"content":"wrong account","revision":0,"operation_id":Uuid::now_v7()})), Some(&alice)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&first, Method::GET, &path, None, Some(&stranger))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&first, Method::GET, &path, None, Some(&alice))
            .await
            .json["revision"],
        0
    );
    let op = Uuid::now_v7();
    let body = json!({"content":"private text","revision":0,"operation_id":op});
    let saved = call(&first, Method::PUT, &path, Some(body.clone()), Some(&alice)).await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_eq!(saved.json["revision"], 1);
    assert_eq!(
        call(&second, Method::PUT, &path, Some(body), Some(&alice))
            .await
            .json["revision"],
        1
    );
    assert_eq!(
        call(&second, Method::GET, &path, None, Some(&bob))
            .await
            .json["content"],
        ""
    );
    let stale = call(
        &second,
        Method::PUT,
        &path,
        Some(json!({"content":"stale","revision":0,"operation_id":Uuid::now_v7()})),
        Some(&alice),
    )
    .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    let cleared = call(
        &first,
        Method::PUT,
        &path,
        Some(json!({"content":"","revision":1,"operation_id":Uuid::now_v7()})),
        Some(&alice),
    )
    .await;
    assert_eq!(cleared.json["revision"], 2);
    assert_eq!(
        call(
            &second,
            Method::PUT,
            &path,
            Some(json!({"content":"stale","revision":1,"operation_id":Uuid::now_v7()})),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &first,
            Method::PUT,
            &path,
            Some(json!({"content":"x".repeat(4001),"revision":2,"operation_id":Uuid::now_v7()})),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn thread_drafts_are_independent_and_require_a_valid_root(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "draftthreadalice").await;
    let _bob = sign_in(&api, "draftthreadbob").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"draftthreadbob"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    assert_eq!(call(&api, Method::POST, &messages, Some(json!({"client_message_id":Uuid::now_v7(),"expected_user_id":Uuid::now_v7(),"content":"wrong account"})), Some(&alice)).await.status, StatusCode::NOT_FOUND);
    let sent = call(
        &api,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"root"})),
        Some(&alice),
    )
    .await;
    let root = sent.json["message"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/draft");
    let thread = json!({"thread_root_id":root,"content":"thread draft","revision":0,"operation_id":Uuid::now_v7()});
    assert_eq!(
        call(&api, Method::PUT, &path, Some(thread), Some(&alice))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &api,
            Method::GET,
            &format!("{path}?thread_root_id={root}"),
            None,
            Some(&alice)
        )
        .await
        .json["content"],
        "thread draft"
    );
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&alice))
            .await
            .json["content"],
        ""
    );
    assert_eq!(
        call(
            &api,
            Method::GET,
            &format!("{path}?thread_root_id={}", Uuid::now_v7()),
            None,
            Some(&alice)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn draft_quote_is_scoped_idempotent_and_cleared_by_send(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "draftquotealice").await;
    let bob = sign_in(&api, "draftquotebob").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"draftquotebob"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let root = call(
        &api,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"quoted"})),
        Some(&bob),
    )
    .await;
    let root_id = root.json["message"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/draft");
    let operation = Uuid::now_v7();
    let body = json!({"content":"answer","reply_to_message_id":root_id,"revision":0,"operation_id":operation});
    let saved = call(&api, Method::PUT, &path, Some(body.clone()), Some(&alice)).await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_eq!(saved.json["reply_to_message_id"], root_id);
    let restored = call(&api, Method::GET, &path, None, Some(&alice)).await;
    assert_eq!(restored.json["reply_to_preview"], "quoted");
    sqlx::query("INSERT INTO user_blocks(blocker_id,blocked_id) SELECT a.id,b.id FROM users a,users b WHERE a.username='draftquotealice' AND b.username='draftquotebob'").execute(&pool).await.unwrap();
    let blocked = call(&api, Method::GET, &path, None, Some(&alice)).await;
    assert!(blocked.json["reply_to_preview"].is_null());
    sqlx::query("DELETE FROM user_blocks WHERE blocker_id=(SELECT id FROM users WHERE username='draftquotealice') AND blocked_id=(SELECT id FROM users WHERE username='draftquotebob')").execute(&pool).await.unwrap();
    assert_eq!(
        call(&api, Method::PUT, &path, Some(body), Some(&alice))
            .await
            .json["revision"],
        1
    );
    assert_eq!(
        call(
            &api,
            Method::PUT,
            &path,
            Some(json!({"content":"answer","revision":0,"operation_id":operation})),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(call(&api, Method::PUT, &path, Some(json!({"content":"answer","reply_to_message_id":Uuid::now_v7(),"revision":1,"operation_id":Uuid::now_v7()})), Some(&alice)).await.status, StatusCode::NOT_FOUND);
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","name":"Other","usernames":["draftquotebob"]})),
        Some(&alice),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED);
    let other_messages = format!(
        "/api/v1/conversations/{}/messages",
        group.json["conversation"]["id"].as_str().unwrap()
    );
    let other = call(
        &api,
        Method::POST,
        &other_messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"other"})),
        Some(&alice),
    )
    .await;
    assert_eq!(other.status, StatusCode::CREATED);
    assert_eq!(call(&api, Method::PUT, &path, Some(json!({"content":"answer","reply_to_message_id":other.json["message"]["id"],"revision":1,"operation_id":Uuid::now_v7()})), Some(&alice)).await.status, StatusCode::NOT_FOUND);
    let client_id = Uuid::now_v7();
    let sent = call(&api, Method::POST, &messages, Some(json!({"client_message_id":client_id,"content":"answer","reply_to_message_id":root_id,"draft_revision":1,"draft_content":"answer"})), Some(&alice)).await;
    assert_eq!(sent.status, StatusCode::CREATED);
    let draft = call(&api, Method::GET, &path, None, Some(&alice)).await;
    assert!(draft.json["reply_to_message_id"].is_null());
    assert_eq!(draft.json["operation_id"], client_id.to_string());
    assert_eq!(draft.json["revision"], 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_draft_edits_do_not_overwrite_each_other(pool: PgPool) {
    let first = app(pool.clone(), Options::default());
    let second = app(pool, Options::default());
    let alice = sign_in(&first, "draftconcurrentalice").await;
    let _bob = sign_in(&first, "draftconcurrentbob").await;
    let created = call(
        &first,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"draftconcurrentbob"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/draft");
    let one = json!({"content":"first","revision":0,"operation_id":Uuid::now_v7()});
    let two = json!({"content":"second","revision":0,"operation_id":Uuid::now_v7()});
    let (one, two) = tokio::join!(
        call(&first, Method::PUT, &path, Some(one), Some(&alice)),
        call(&second, Method::PUT, &path, Some(two), Some(&alice))
    );
    assert!(
        (one.status == StatusCode::OK && two.status == StatusCode::CONFLICT)
            || (two.status == StatusCode::OK && one.status == StatusCode::CONFLICT)
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sending_clears_only_the_matching_revision_atomically(pool: PgPool) {
    let api = app(pool, Options::default());
    let alice = sign_in(&api, "draftsendalice").await;
    let _bob = sign_in(&api, "draftsendbob").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"draftsendbob"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    let path = format!("/api/v1/conversations/{conversation}/draft");
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let write = |content: &str, revision: i64| json!({"content":content,"revision":revision,"operation_id":Uuid::now_v7()});
    assert_eq!(
        call(
            &api,
            Method::PUT,
            &path,
            Some(write("first", 0)),
            Some(&alice)
        )
        .await
        .json["revision"],
        1
    );
    let key = Uuid::now_v7();
    let message = json!({"client_message_id":key,"content":"first","draft_revision":1,"draft_content":"first"});
    assert_eq!(
        call(
            &api,
            Method::POST,
            &messages,
            Some(message.clone()),
            Some(&alice)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let cleared = call(&api, Method::GET, &path, None, Some(&alice)).await;
    assert_eq!(cleared.json["content"], "");
    assert_eq!(cleared.json["revision"], 2);
    assert_eq!(
        call(
            &api,
            Method::PUT,
            &path,
            Some(write("newer", 2)),
            Some(&alice)
        )
        .await
        .json["revision"],
        3
    );
    assert_eq!(
        call(&api, Method::POST, &messages, Some(message), Some(&alice))
            .await
            .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&alice))
            .await
            .json["content"],
        "newer"
    );
    let stale = json!({"client_message_id":Uuid::now_v7(),"content":"first","draft_revision":1,"draft_content":"first"});
    assert_eq!(
        call(&api, Method::POST, &messages, Some(stale), Some(&alice))
            .await
            .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&alice))
            .await
            .json["content"],
        "newer"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn losing_membership_removes_draft_and_denies_access(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "draftleavealice").await;
    let _bob = sign_in(&api, "draftleavebob").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["draftleavebob"],"name":"Draft group"})),
        Some(&alice),
    )
    .await;
    let conversation =
        Uuid::parse_str(created.json["conversation"]["id"].as_str().unwrap()).unwrap();
    let path = format!("/api/v1/conversations/{conversation}/draft");
    let saved = call(
        &api,
        Method::PUT,
        &path,
        Some(json!({"content":"private","revision":0,"operation_id":Uuid::now_v7()})),
        Some(&alice),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK);
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='draftleavealice'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM conversation_members WHERE conversation_id=$1 AND user_id=$2")
        .bind(conversation)
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&alice))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_drafts WHERE conversation_id=$1 AND user_id=$2",
    )
    .bind(conversation)
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0);
}
