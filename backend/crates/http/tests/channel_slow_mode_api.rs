mod common;

use axum::http::{Method, StatusCode, header};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn slow_mode_is_authorized_shared_per_user_and_idempotent(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let other_instance = common::app(pool.clone(), Options::default());
    register(&app, "owner").await;
    let member = register(&app, "member").await;
    let member_id = Uuid::parse_str(member.json["user"]["id"].as_str().unwrap()).unwrap();
    register(&app, "outsider").await;
    let owner = sign_in_existing(&app, "owner").await;
    let member = sign_in_existing(&app, "member").await;
    let outsider = sign_in_existing(&app, "outsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Test community"})),
        Some(&owner),
    )
    .await;
    let id = community.json["community"]["id"].as_str().unwrap();
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    assert_eq!(
        call(
            &app,
            Method::POST,
            "/api/v1/communities/join",
            Some(json!({"invite_code":invite.json["invite_code"]})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::OK
    );
    let channel = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/channels"),
        Some(json!({"name":"chat"})),
        Some(&owner),
    )
    .await;
    let channel_id = channel.json["channel"]["id"].as_str().unwrap();
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let setting = format!("/api/v1/communities/{id}/channels/{channel_id}/slow-mode");
    assert_eq!(
        call(&app, Method::GET, &setting, None, Some(&member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &setting,
            Some(json!({"seconds":60})),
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
            &setting,
            Some(json!({"seconds":21601})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &setting,
            Some(json!({"seconds":60})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, Method::GET, &setting, None, Some(&owner))
            .await
            .json["seconds"],
        60
    );
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let first = json!({"client_message_id":Uuid::now_v7(),"content":"first"});
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(first.clone()),
            Some(&member)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &other_instance,
            Method::POST,
            &messages,
            Some(first),
            Some(&member)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let rejected = call(
        &other_instance,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"second"})),
        Some(&member),
    )
    .await;
    assert_eq!(
        rejected.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{:?}",
        rejected.json
    );
    assert_eq!(rejected.code(), "SLOW_MODE");
    assert!(
        rejected
            .headers
            .get(header::RETRY_AFTER)
            .unwrap()
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"other member"})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    sqlx::query("UPDATE channel_slow_mode_sends SET last_sent_at=clock_timestamp()-interval '61 seconds' WHERE channel_id=$1 AND user_id=$2").bind(Uuid::parse_str(channel_id).unwrap()).bind(member_id).execute(&pool).await.unwrap();
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"after interval"})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &setting,
            Some(json!({"seconds":0})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"disabled"})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &setting,
            Some(json!({"seconds":60})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    sqlx::query("UPDATE channel_slow_mode_sends SET last_sent_at=clock_timestamp()-interval '61 seconds' WHERE channel_id=$1 AND user_id=$2").bind(Uuid::parse_str(channel_id).unwrap()).bind(member_id).execute(&pool).await.unwrap();
    let (left, right) = tokio::join!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"concurrent one"})),
            Some(&member)
        ),
        call(
            &other_instance,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"concurrent two"})),
            Some(&member)
        ),
    );
    assert!(
        (left.status == StatusCode::CREATED && right.status == StatusCode::TOO_MANY_REQUESTS)
            || (right.status == StatusCode::CREATED
                && left.status == StatusCode::TOO_MANY_REQUESTS)
    );
    let audit = call(
        &app,
        Method::GET,
        &format!("/api/v1/communities/{id}/audit"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(
        audit.json["events"][0]["event_type"],
        "channel.slow_mode_updated"
    );
    assert_eq!(audit.json["events"][0]["details"]["seconds"], 60);
}
