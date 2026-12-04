mod common;
use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn private_duplicate_limits_cover_sends_edits_and_idempotent_retries(pool: PgPool) {
    let other = app(
        pool.clone(),
        Options {
            private_duplicate_limit: 1,
            ..Options::default()
        },
    );
    let app = app(
        pool.clone(),
        Options {
            private_duplicate_limit: 1,
            ..Options::default()
        },
    );
    for name in ["sender", "peerone", "peertwo"] {
        register(&app, name).await;
    }
    let sender = sign_in_existing(&app, "sender").await;
    let mut conversations = Vec::new();
    for name in ["peerone", "peertwo"] {
        let result = call(
            &app,
            Method::POST,
            "/api/v1/conversations",
            Some(json!({"type":"direct","username":name})),
            Some(&sender),
        )
        .await;
        assert_eq!(result.status, StatusCode::CREATED, "{:?}", result.json);
        conversations.push(
            result.json["conversation"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let first = format!("/api/v1/conversations/{}/messages", conversations[0]);
    let second = format!("/api/v1/conversations/{}/messages", conversations[1]);
    let key = Uuid::now_v7();
    let one = call(
        &app,
        Method::POST,
        &first,
        Some(json!({"client_message_id":key,"content":"same text"})),
        Some(&sender),
    )
    .await;
    assert_eq!(one.status, StatusCode::CREATED);
    assert_eq!(
        call(
            &app,
            Method::POST,
            &first,
            Some(json!({"client_message_id":key,"content":"same text"})),
            Some(&sender)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let blocked = call(
        &other,
        Method::POST,
        &second,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":" SAME TEXT "})),
        Some(&sender),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(blocked.json["error"]["code"], "SPAM_BLOCKED");
    assert!(
        !blocked.json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("community")
    );
    let group = call(
        &app,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"group","usernames":["peerone","peertwo"],"name":"Group"})),
        Some(&sender),
    )
    .await;
    assert_eq!(group.status, StatusCode::CREATED);
    let group_id = group.json["conversation"]["id"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            Method::POST,
            &format!("/api/v1/conversations/{group_id}/messages"),
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"same text"})),
            Some(&sender)
        )
        .await
        .status,
        StatusCode::TOO_MANY_REQUESTS
    );
    let different = call(
        &app,
        Method::POST,
        &second,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"different"})),
        Some(&sender),
    )
    .await;
    assert_eq!(different.status, StatusCode::CREATED);
    let id = different.json["message"]["id"].as_str().unwrap();
    let edit = call(
        &app,
        Method::PATCH,
        &format!("{second}/{id}"),
        Some(json!({"content":"same text"})),
        Some(&sender),
    )
    .await;
    assert_eq!(edit.status, StatusCode::TOO_MANY_REQUESTS);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM private_spam_hashes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 2);
    sqlx::query("UPDATE private_spam_hashes SET observed_at=now()-interval '2 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    rustchat_infrastructure::postgres::PgMessageRepository::new(pool.clone())
        .cleanup_expired_spam_edits()
        .await
        .unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM private_spam_hashes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    assert_eq!(
        call(
            &app,
            Method::POST,
            &second,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"same text"})),
            Some(&sender)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let one = call(
        &app,
        Method::POST,
        &first,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"race content"})),
        Some(&sender),
    );
    let two = call(
        &other,
        Method::POST,
        &second,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"race content"})),
        Some(&sender),
    );
    let (one, two) = tokio::join!(one, two);
    let statuses = [one.status, two.status];
    assert!(statuses.contains(&StatusCode::CREATED));
    assert!(statuses.contains(&StatusCode::TOO_MANY_REQUESTS));
}
