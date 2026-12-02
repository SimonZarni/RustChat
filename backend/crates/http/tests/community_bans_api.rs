mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn active_bans_are_filtered_and_cursor_paged(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    register(&app, "banowner").await;
    register(&app, "outsider").await;
    let owner = sign_in_existing(&app, "banowner").await;
    let outsider = sign_in_existing(&app, "outsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Ban pages"})),
        Some(&owner),
    )
    .await;
    let community_id =
        Uuid::parse_str(community.json["community"]["id"].as_str().unwrap()).unwrap();
    sqlx::query("INSERT INTO users(id,username,password_hash,created_at) SELECT gen_random_uuid(),'banuser' || n,'unused',now() FROM generate_series(1,110) n").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO community_bans(community_id,user_id,created_at,expires_at,target_rank) SELECT $1,id,now(),CASE WHEN substring(username from 8)::int % 2 = 0 THEN now()+interval '1 day' ELSE NULL END,2147483647 FROM users WHERE username LIKE 'banuser%'").bind(community_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO users(id,username,password_hash,created_at) VALUES(gen_random_uuid(),'expireduser','unused',now())").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO community_bans(community_id,user_id,created_at,expires_at,target_rank) SELECT $1,id,now()-interval '2 days',now()-interval '1 day',2147483647 FROM users WHERE username='expireduser'").bind(community_id).execute(&pool).await.unwrap();
    let path = format!("/api/v1/communities/{community_id}/bans");
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let mut cursor = None;
    let mut ids = Vec::new();
    loop {
        let url = match &cursor {
            Some(value) => format!("{path}?limit=40&after={value}"),
            None => format!("{path}?limit=40"),
        };
        let response = call(&app, Method::GET, &url, None, Some(&owner)).await;
        assert_eq!(response.status, StatusCode::OK, "{:?}", response.json);
        ids.extend(
            response.json["bans"]
                .as_array()
                .unwrap()
                .iter()
                .map(|ban| ban["user_id"].as_str().unwrap().to_owned()),
        );
        cursor = response.json["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 110);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        110
    );
    let permanent = call(
        &app,
        Method::GET,
        &format!("{path}?kind=permanent"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(permanent.json["bans"].as_array().unwrap().len(), 55);
    let temporary = call(
        &app,
        Method::GET,
        &format!("{path}?kind=temporary&search=BANUSER10"),
        None,
        Some(&owner),
    )
    .await;
    assert!(!temporary.json["bans"].as_array().unwrap().is_empty());
    assert!(
        temporary.json["bans"]
            .as_array()
            .unwrap()
            .iter()
            .all(
                |ban| ban["username"].as_str().unwrap().contains("banuser10")
                    && !ban["expires_at"].is_null()
            )
    );
    for query in ["kind=other", "limit=0", "limit=101", "after=bad"] {
        assert_eq!(
            call(
                &app,
                Method::GET,
                &format!("{path}?{query}"),
                None,
                Some(&owner)
            )
            .await
            .status,
            StatusCode::BAD_REQUEST
        );
    }
}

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
