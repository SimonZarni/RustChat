//! Outgoing webhooks: authorization, durable queue, retry and confidentiality.
mod common;
use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::{MIGRATOR, outgoing_webhooks::PgOutgoingWebhooks};
use serde_json::json;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn managed_hooks_queue_selected_events_and_retry_safely(pool: PgPool) {
    let app = app(
        pool.clone(),
        Options {
            outgoing_webhooks: true,
            ..Options::default()
        },
    );
    register(&app, "hookowner").await;
    register(&app, "hookoutsider").await;
    let owner = sign_in_existing(&app, "hookowner").await;
    let outsider = sign_in_existing(&app, "hookoutsider").await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Hooks"})),
        Some(&owner),
    )
    .await;
    let community = created.json["community"]["id"].as_str().unwrap();
    let base = format!("/api/v1/communities/{community}/outgoing-webhooks");
    let input = json!({"name":"Audit","destination":"https://example.invalid/private-token","events":["message.created"]});
    assert_eq!(
        call(
            &app,
            Method::POST,
            &base,
            Some(input.clone()),
            Some(&outsider)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(call(&app,Method::POST,&base,Some(json!({"name":"bad","destination":"https://127.0.0.1/","events":["message.created"]})),Some(&owner)).await.status,StatusCode::UNPROCESSABLE_ENTITY);
    let hook = call(&app, Method::POST, &base, Some(input), Some(&owner)).await;
    assert_eq!(hook.status, StatusCode::CREATED, "{:?}", hook.json);
    let id = hook.json["webhook"]["id"].as_str().unwrap();
    assert!(hook.json["secret"].as_str().unwrap().len() > 30);
    assert!(hook.json.to_string().find("private-token").is_none());
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT destination_ciphertext FROM outgoing_webhooks WHERE id=$1")
            .bind(Uuid::parse_str(id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains("private-token"));
    let list = call(&app, Method::GET, &base, None, Some(&owner)).await;
    assert!(list.json.to_string().find("private-token").is_none());
    assert!(list.json["webhooks"][0].get("secret").is_none());
    assert_eq!(
        call(&app, Method::GET, &base, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let channel = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"events"})),
        Some(&owner),
    )
    .await;
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let client = Uuid::now_v7();
    for _ in 0..2 {
        assert_eq!(
            call(
                &app,
                Method::POST,
                &messages,
                Some(json!({"client_message_id":client,"content":"private text"})),
                Some(&owner)
            )
            .await
            .status,
            StatusCode::CREATED
        );
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outgoing_webhook_deliveries WHERE webhook_id=$1")
            .bind(Uuid::parse_str(id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    let payload: serde_json::Value =
        sqlx::query_scalar("SELECT payload FROM outgoing_webhook_deliveries WHERE webhook_id=$1")
            .bind(Uuid::parse_str(id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!payload.to_string().contains("private text"));
    sqlx::query("INSERT INTO outgoing_webhook_deliveries(id,webhook_id,event_type,payload) SELECT gen_random_uuid(),$1,'message.created','{}'::jsonb FROM generate_series(1,9999)").bind(Uuid::parse_str(id).unwrap()).execute(&pool).await.unwrap();
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"queue full"})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let dropped: i64 =
        sqlx::query_scalar("SELECT dropped_events FROM outgoing_webhooks WHERE id=$1")
            .bind(Uuid::parse_str(id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(dropped, 1);
    sqlx::query(
        "DELETE FROM outgoing_webhook_deliveries WHERE webhook_id=$1 AND payload='{}'::jsonb",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    let worker = Arc::new(PgOutgoingWebhooks::new(pool.clone(), [7; 32]));
    let other = Arc::new(PgOutgoingWebhooks::new(pool.clone(), [7; 32]));
    let (first, second) = tokio::join!(worker.deliver_one(), other.deliver_one());
    assert_ne!(first.unwrap(), second.unwrap());
    let history = call(
        &app,
        Method::GET,
        &format!("{base}/{id}/deliveries"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(history.json["deliveries"][0]["attempts"], 1);
    assert!(history.json["deliveries"][0]["outcome"].is_null());
    let next: bool = sqlx::query_scalar(
        "SELECT next_attempt_at>now() FROM outgoing_webhook_deliveries WHERE webhook_id=$1",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(next);
    sqlx::query("UPDATE outgoing_webhook_deliveries SET attempts=4,next_attempt_at=now() WHERE webhook_id=$1").bind(Uuid::parse_str(id).unwrap()).execute(&pool).await.unwrap();
    assert!(worker.deliver_one().await.unwrap());
    let failed = call(
        &app,
        Method::GET,
        &format!("{base}/{id}/deliveries"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(failed.json["deliveries"][0]["attempts"], 5);
    assert_eq!(failed.json["deliveries"][0]["outcome"], "failed");
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"another"})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let update = json!({"enabled":false,"events":["member.joined"]});
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &format!("{base}/{id}"),
            Some(update.clone()),
            Some(&outsider)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &format!("{base}/{id}"),
            Some(update),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let left:i64=sqlx::query_scalar("SELECT count(*) FROM outgoing_webhook_deliveries WHERE webhook_id=$1 AND completed_at IS NULL").bind(Uuid::parse_str(id).unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &format!("{base}/{id}"),
            Some(json!({"enabled":true,"events":["member.joined"]})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":5})),
        Some(&owner),
    )
    .await;
    let join = json!({"invite_code":invite.json["invite_code"]});
    for _ in 0..2 {
        assert_eq!(
            call(
                &app,
                Method::POST,
                "/api/v1/communities/join",
                Some(join.clone()),
                Some(&outsider)
            )
            .await
            .status,
            StatusCode::OK
        );
    }
    let joins:i64=sqlx::query_scalar("SELECT count(*) FROM outgoing_webhook_deliveries WHERE webhook_id=$1 AND event_type='member.joined'").bind(Uuid::parse_str(id).unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(joins, 1);
    assert_eq!(
        call(
            &app,
            Method::DELETE,
            &format!("{base}/{id}"),
            None,
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
}
