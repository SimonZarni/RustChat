//! Spam and duplicate controls.

use super::*;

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
