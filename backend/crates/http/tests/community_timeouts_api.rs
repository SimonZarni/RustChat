mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn timeout_blocks_new_channel_messages_and_edits_but_not_accepted_retries(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = register(&app, "owner").await;
    let member = register(&app, "member").await;
    let outsider = register(&app, "outsider").await;
    let owner_id = owner.json["user"]["id"].as_str().unwrap();
    let member_id = member.json["user"]["id"].as_str().unwrap();
    assert_eq!(outsider.status, StatusCode::CREATED);
    let owner = sign_in_existing(&app, "owner").await;
    let member = sign_in_existing(&app, "member").await;
    let outsider = sign_in_existing(&app, "outsider").await;
    let created = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Test community"})),
        Some(&owner),
    )
    .await;
    let id = created.json["community"]["id"].as_str().unwrap();
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    let join = json!({"invite_code":invite.json["invite_code"]});
    assert_eq!(
        call(
            &app,
            Method::POST,
            "/api/v1/communities/join",
            Some(join.clone()),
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
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let message_body = json!({"client_message_id":Uuid::now_v7(),"content":"before timeout"});
    let first = call(
        &app,
        Method::POST,
        &messages,
        Some(message_body.clone()),
        Some(&member),
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.json);
    let message_id = first.json["message"]["id"].as_str().unwrap();
    let path = format!("/api/v1/communities/{id}/timeouts");
    let target = format!("{path}/{member_id}");
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &target,
            Some(json!({"duration_seconds":3600})),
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
            &format!("{path}/{owner_id}"),
            Some(json!({"duration_seconds":3600})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &target,
            Some(json!({"duration_seconds":0})),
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
            &target,
            Some(json!({"duration_seconds":3600})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&owner))
            .await
            .json["timeouts"][0]["username"],
        "member"
    );
    let blocked = call(
        &app,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"blocked"})),
        Some(&member),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    assert_eq!(blocked.json["error"]["code"], "MEMBER_TIMED_OUT");
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(message_body),
            Some(&member)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &app,
            Method::PATCH,
            &format!("{messages}/{message_id}"),
            Some(json!({"content":"changed"})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            Method::DELETE,
            &format!("/api/v1/communities/{id}/members"),
            None,
            Some(&member)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            "/api/v1/communities/join",
            Some(join),
            Some(&member)
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"still blocked"})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, Method::DELETE, &target, None, Some(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"allowed"})),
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
            &target,
            Some(json!({"duration_seconds":3600})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    sqlx::query("UPDATE community_timeouts SET created_at=now()-interval '2 hours', expires_at=now()-interval '1 hour' WHERE community_id=$1 AND user_id=$2").bind(Uuid::parse_str(id).unwrap()).bind(Uuid::parse_str(member_id).unwrap()).execute(&pool).await.unwrap();
    assert_eq!(
        call(
            &app,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"expired"})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let audit = call(
        &app,
        Method::GET,
        &format!("/api/v1/communities/{id}/audit"),
        None,
        Some(&owner),
    )
    .await;
    let kinds: Vec<_> = audit.json["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["event_type"].as_str())
        .collect();
    assert!(kinds.contains(&"member.timed_out"));
    assert!(kinds.contains(&"member.timeout_cleared"));
    let moderator = register(&app, "moderator").await;
    let peer = register(&app, "peer").await;
    let moderator_id = moderator.json["user"]["id"].as_str().unwrap();
    let peer_id = peer.json["user"]["id"].as_str().unwrap();
    let moderator = sign_in_existing(&app, "moderator").await;
    let peer = sign_in_existing(&app, "peer").await;
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":5})),
        Some(&owner),
    )
    .await;
    for cookie in [&moderator, &peer] {
        assert_eq!(
            call(
                &app,
                Method::POST,
                "/api/v1/communities/join",
                Some(json!({"invite_code":invite.json["invite_code"]})),
                Some(cookie)
            )
            .await
            .status,
            StatusCode::OK
        );
    }
    let role = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/roles"),
        Some(json!({"name":"Moderator","permissions":16})),
        Some(&owner),
    )
    .await;
    let role_id = role.json["role"]["id"].as_str().unwrap();
    for user in [moderator_id, peer_id] {
        assert_eq!(
            call(
                &app,
                Method::POST,
                &format!("/api/v1/communities/{id}/members/{user}/roles/{role_id}"),
                None,
                Some(&owner)
            )
            .await
            .status,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &format!("{path}/{peer_id}"),
            Some(json!({"duration_seconds":3600})),
            Some(&moderator)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &format!("{path}/{owner_id}"),
            Some(json!({"duration_seconds":3600})),
            Some(&moderator)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::PUT,
            &target,
            Some(json!({"duration_seconds":3600})),
            Some(&moderator)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
}
