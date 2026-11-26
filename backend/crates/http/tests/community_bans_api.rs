mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn bans_enforce_membership_hierarchy_expiry_and_audit(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = register(&app, "owner").await;
    let moderator = register(&app, "moderator").await;
    let peer = register(&app, "peer").await;
    let member = register(&app, "member").await;
    let owner_id = owner.json["user"]["id"].as_str().unwrap();
    let mod_id = moderator.json["user"]["id"].as_str().unwrap();
    let peer_id = peer.json["user"]["id"].as_str().unwrap();
    let member_id = member.json["user"]["id"].as_str().unwrap();
    let owner = sign_in_existing(&app, "owner").await;
    let moderator = sign_in_existing(&app, "moderator").await;
    let peer = sign_in_existing(&app, "peer").await;
    let member = sign_in_existing(&app, "member").await;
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
        Some(json!({"ttl_seconds":3600,"max_uses":20})),
        Some(&owner),
    )
    .await;
    let join = json!({"invite_code":invite.json["invite_code"]});
    for cookie in [&moderator, &peer, &member] {
        assert_eq!(
            call(
                &app,
                Method::POST,
                "/api/v1/communities/join",
                Some(join.clone()),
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
    assert_eq!(role.status, StatusCode::CREATED);
    let role_id = role.json["role"]["id"].as_str().unwrap();
    for user in [mod_id, peer_id] {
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
    let base = format!("/api/v1/communities/{id}/bans");
    let body = json!({"duration_seconds":3600});
    for target in [owner_id, peer_id] {
        assert_eq!(
            call(
                &app,
                Method::POST,
                &format!("{base}/{target}"),
                Some(body.clone()),
                Some(&moderator)
            )
            .await
            .status,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        call(
            &app,
            Method::POST,
            &format!("{base}/{member_id}"),
            Some(body.clone()),
            Some(&member)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &format!("{base}/{mod_id}"),
            Some(body.clone()),
            Some(&member)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &format!("{base}/{member_id}"),
            Some(json!({"duration_seconds":0})),
            Some(&moderator)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &format!("{base}/{member_id}"),
            Some(body.clone()),
            Some(&moderator)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, Method::GET, &base, None, Some(&peer)).await.json["bans"][0]["username"],
        "member"
    );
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
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::DELETE,
            &format!("{base}/{member_id}"),
            None,
            Some(&peer)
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
            Some(join.clone()),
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
            &format!("{base}/{member_id}"),
            Some(body),
            Some(&moderator)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    sqlx::query("UPDATE community_bans SET created_at=now()-interval '2 hours', expires_at=now()-interval '1 hour' WHERE community_id=$1 AND user_id=$2")
        .bind(Uuid::parse_str(id).unwrap()).bind(Uuid::parse_str(member_id).unwrap()).execute(&pool).await.unwrap();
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
    assert!(kinds.contains(&"member.banned"));
    assert!(kinds.contains(&"member.unbanned"));
}
