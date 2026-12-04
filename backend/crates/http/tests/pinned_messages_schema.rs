mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn pin_storage_enforces_message_conversation_and_uniqueness(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let owner = sign_in(&api, "pin_schema_owner").await;
    let community = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Pin storage"})),
        Some(&owner),
    )
    .await;
    let community_id = community.json["community"]["id"].as_str().unwrap();
    let channels = format!("/api/v1/communities/{community_id}/channels");
    let first = call(
        &api,
        Method::POST,
        &channels,
        Some(json!({"name":"first"})),
        Some(&owner),
    )
    .await;
    let second = call(
        &api,
        Method::POST,
        &channels,
        Some(json!({"name":"second"})),
        Some(&owner),
    )
    .await;
    let first_id =
        Uuid::parse_str(first.json["channel"]["conversation_id"].as_str().unwrap()).unwrap();
    let second_id =
        Uuid::parse_str(second.json["channel"]["conversation_id"].as_str().unwrap()).unwrap();
    let sent = call(
        &api,
        Method::POST,
        &format!("/api/v1/conversations/{first_id}/messages"),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"a pin"})),
        Some(&owner),
    )
    .await;
    assert_eq!(sent.status, StatusCode::CREATED);
    let message_id = Uuid::parse_str(sent.json["message"]["id"].as_str().unwrap()).unwrap();
    assert_eq!(
        call(
            &api,
            Method::PUT,
            &format!("/api/v1/conversations/{second_id}/messages/{message_id}/pin"),
            None,
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let insert = "INSERT INTO pinned_messages (conversation_id, message_id) VALUES ($1, $2)";
    assert!(
        sqlx::query(insert)
            .bind(second_id)
            .bind(message_id)
            .execute(&pool)
            .await
            .is_err()
    );
    sqlx::query(insert)
        .bind(first_id)
        .bind(message_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        sqlx::query(insert)
            .bind(first_id)
            .bind(message_id)
            .execute(&pool)
            .await
            .is_err()
    );
    sqlx::query("DELETE FROM messages WHERE id = $1")
        .bind(message_id)
        .execute(&pool)
        .await
        .unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM pinned_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn pin_api_authorizes_and_removes_deleted_messages(pool: PgPool) {
    let api = app(pool, Options::default());
    let owner = sign_in(&api, "pinowner").await;
    let outsider = sign_in(&api, "pinoutsider").await;
    let community = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Pinned messages"})),
        Some(&owner),
    )
    .await;
    let community_id = community.json["community"]["id"].as_str().unwrap();
    let channel = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community_id}/channels"),
        Some(json!({"name":"pins"})),
        Some(&owner),
    )
    .await;
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let sent = call(
        &api,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"hello"})),
        Some(&owner),
    )
    .await;
    let message_id = sent.json["message"]["id"].as_str().unwrap();
    let pin = format!("{messages}/{message_id}/pin");
    let list = format!("/api/v1/conversations/{conversation}/pins");
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&owner))
            .await
            .json["messages"][0]["id"],
        message_id
    );
    assert_eq!(
        call(
            &api,
            Method::DELETE,
            &format!("{messages}/{message_id}"),
            None,
            Some(&owner)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&owner))
            .await
            .json["messages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn group_pins_respect_blocks_membership_and_idempotent_unpin(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let owner = sign_in(&api, "pinowner2").await;
    let peer = sign_in(&api, "pinpeer2").await;
    let group = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["pinpeer2"],"name":"Pins"})),
        Some(&owner),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED, "{:?}", group.json);
    let conversation = group.json["conversation"]["id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let sent = call(
        &api,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"private text"})),
        Some(&owner),
    )
    .await;
    assert_eq!(sent.status, StatusCode::CREATED);
    let id = sent.json["message"]["id"].as_str().unwrap();
    let pin = format!("{messages}/{id}/pin");
    let list = format!("/api/v1/conversations/{conversation}/pins");
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&peer))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&peer)).await.json["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        call(&api, Method::DELETE, &pin, None, Some(&peer))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::DELETE, &pin, None, Some(&peer))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/blocks",
            Some(json!({"username":"pinowner2"})),
            Some(&peer)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&peer)).await.json["messages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        call(&api, Method::DELETE, &pin, None, Some(&peer))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let peer_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='pinpeer2'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let conversation_id = Uuid::parse_str(conversation).unwrap();
    sqlx::query("DELETE FROM conversation_members WHERE conversation_id=$1 AND user_id=$2")
        .bind(conversation_id)
        .bind(peer_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&peer))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn pin_limit_is_enforced_for_concurrent_requests(pool: PgPool) {
    let first = app(pool.clone(), Options::default());
    let second = app(pool, Options::default());
    let owner = sign_in(&first, "pinlimitowner").await;
    let _peer = sign_in(&first, "pinlimitpeer").await;
    let group = call(
        &first,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["pinlimitpeer"],"name":"Limit"})),
        Some(&owner),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED);
    let conversation = group.json["conversation"]["id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let mut paths = Vec::new();
    for i in 0..51 {
        let sent = call(
            &first,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":format!("pin {i}")})),
            Some(&owner),
        )
        .await;
        assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.json);
        paths.push(format!(
            "{messages}/{}/pin",
            sent.json["message"]["id"].as_str().unwrap()
        ));
    }
    for path in paths.iter().take(49) {
        assert_eq!(
            call(&first, Method::PUT, path, None, Some(&owner))
                .await
                .status,
            StatusCode::NO_CONTENT
        );
    }
    let (one, two) = tokio::join!(
        call(&first, Method::PUT, &paths[49], None, Some(&owner)),
        call(&second, Method::PUT, &paths[50], None, Some(&owner))
    );
    assert!(
        (one.status == StatusCode::NO_CONTENT && two.status == StatusCode::CONFLICT)
            || (two.status == StatusCode::NO_CONTENT && one.status == StatusCode::CONFLICT)
    );
    let pins = call(
        &first,
        Method::GET,
        &format!("/api/v1/conversations/{conversation}/pins"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(pins.json["messages"].as_array().unwrap().len(), 50);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn channel_pins_require_manage_messages_and_are_audited(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let owner = sign_in(&api, "pinmodowner").await;
    let member = sign_in(&api, "pinmodmember").await;
    let community = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Pin permission"})),
        Some(&owner),
    )
    .await;
    let community_id =
        Uuid::parse_str(community.json["community"]["id"].as_str().unwrap()).unwrap();
    let channel = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community_id}/channels"),
        Some(json!({"name":"chat"})),
        Some(&owner),
    )
    .await;
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let conversation_id = Uuid::parse_str(conversation).unwrap();
    let user_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='pinmodmember'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO community_members(community_id,user_id,joined_at) VALUES($1,$2,now())",
    )
    .bind(community_id)
    .bind(user_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO conversation_members(conversation_id,user_id,joined_at) VALUES($1,$2,now())",
    )
    .bind(conversation_id)
    .bind(user_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO community_member_roles(community_id,user_id,role_id) SELECT $1,$2,id FROM community_roles WHERE community_id=$1 AND is_default").bind(community_id).bind(user_id).execute(&pool).await.unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let sent = call(
        &api,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"audited"})),
        Some(&owner),
    )
    .await;
    let message_id = sent.json["message"]["id"].as_str().unwrap();
    let pin = format!("{messages}/{message_id}/pin");
    let list = format!("/api/v1/conversations/{conversation}/pins");
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::PUT, &pin, None, Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::GET, &list, None, Some(&member))
            .await
            .json["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        call(&api, Method::DELETE, &pin, None, Some(&member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::DELETE, &pin, None, Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let events: Vec<String> = sqlx::query_scalar("SELECT event_type FROM community_audit_log WHERE community_id=$1 AND event_type IN ('message.pinned','message.unpinned') ORDER BY created_at,id").bind(community_id).fetch_all(&pool).await.unwrap();
    assert_eq!(events, vec!["message.pinned", "message.unpinned"]);
}
