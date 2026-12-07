mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn member_search_is_paged_filtered_and_permission_scoped(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let owner = sign_in(&api, "searchowner").await;
    let member = sign_in(&api, "searchmember").await;
    let outsider = sign_in(&api, "searchoutsider").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Search community"})),
        Some(&owner),
    )
    .await;
    let community = created.json["community"]["id"].as_str().unwrap();
    let community_id = Uuid::parse_str(community).unwrap();
    let invite = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    assert_eq!(
        call(
            &api,
            Method::POST,
            "/api/v1/communities/join",
            Some(json!({"invite_code":invite.json["invite_code"]})),
            Some(&member)
        )
        .await
        .status,
        StatusCode::OK
    );
    sqlx::query("INSERT INTO users(id,username,password_hash,created_at) SELECT gen_random_uuid(),'person'||lpad(g::text,3,'0'),'unused',now() FROM generate_series(1,105) g").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO community_members(community_id,user_id,joined_at) SELECT $1,id,now() FROM users WHERE username LIKE 'person%'").bind(community_id).execute(&pool).await.unwrap();
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO community_roles(id,community_id,name,position,permissions,is_default) VALUES($1,$2,'Helpers',100,0,false)").bind(role).bind(community_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO community_member_roles(community_id,user_id,role_id) SELECT $1,id,$2 FROM users WHERE username IN ('person001','person002')").bind(community_id).bind(role).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO community_timeouts(community_id,user_id,created_at,expires_at,target_rank) SELECT $1,id,now(),now()+interval '1 hour',2147483647 FROM users WHERE username='person001'").bind(community_id).execute(&pool).await.unwrap();
    let target: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='person001'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let roles_path = format!("/api/v1/communities/{community}/members/{target}/roles");
    let assigned = call(&api, Method::GET, &roles_path, None, Some(&owner)).await;
    assert_eq!(assigned.status, StatusCode::OK);
    assert!(
        assigned.json["role_ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == &json!(role))
    );
    assert_eq!(
        call(&api, Method::GET, &roles_path, None, Some(&member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::GET, &roles_path, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let channel = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"testing"})),
        Some(&owner),
    )
    .await;
    assert_eq!(channel.status, StatusCode::CREATED);
    let channel_id = channel.json["channel"]["id"].as_str().unwrap();
    let override_path = format!("/api/v1/channels/{channel_id}/permissions/{role}");
    let initial = call(&api, Method::GET, &override_path, None, Some(&owner)).await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(initial.json, json!({"allow":0,"deny":0,"revision":0}));
    assert_eq!(
        call(&api, Method::GET, &override_path, None, Some(&member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&api, Method::GET, &override_path, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &api,
            Method::PUT,
            &override_path,
            Some(json!({"allow":512,"deny":128})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&api, Method::GET, &override_path, None, Some(&owner))
            .await
            .json,
        json!({"allow":512,"deny":128,"revision":1})
    );
    let (a, b) = tokio::join!(
        call(
            &api,
            Method::PUT,
            &override_path,
            Some(json!({"allow":64,"deny":0,"expected_revision":1})),
            Some(&owner)
        ),
        call(
            &api,
            Method::PUT,
            &override_path,
            Some(json!({"allow":0,"deny":64,"expected_revision":1})),
            Some(&owner)
        )
    );
    assert!(
        (a.status == StatusCode::NO_CONTENT && b.status == StatusCode::CONFLICT)
            || (b.status == StatusCode::NO_CONTENT && a.status == StatusCode::CONFLICT)
    );
    let current = call(&api, Method::GET, &override_path, None, Some(&owner)).await;
    assert_eq!(current.json["revision"], 2);
    let stale = call(
        &api,
        Method::PUT,
        &override_path,
        Some(json!({"allow":512,"deny":0,"expected_revision":1})),
        Some(&owner),
    )
    .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert_eq!(
        call(&api, Method::GET, &override_path, None, Some(&owner))
            .await
            .json,
        current.json
    );
    assert_eq!(
        call(
            &api,
            Method::PUT,
            &override_path,
            Some(json!({"allow":512,"deny":0,"expected_revision":-1})),
            Some(&owner)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let another_role = Uuid::now_v7();
    sqlx::query("INSERT INTO community_roles(id,community_id,name,position,permissions,is_default) VALUES($1,$2,'Another',101,0,false)").bind(another_role).bind(community_id).execute(&pool).await.unwrap();
    let fresh_path = format!("/api/v1/channels/{channel_id}/permissions/{another_role}");
    let (first, second) = tokio::join!(
        call(
            &api,
            Method::PUT,
            &fresh_path,
            Some(json!({"allow":64,"deny":0,"expected_revision":0})),
            Some(&owner)
        ),
        call(
            &api,
            Method::PUT,
            &fresh_path,
            Some(json!({"allow":0,"deny":64,"expected_revision":0})),
            Some(&owner)
        )
    );
    assert!(
        (first.status == StatusCode::NO_CONTENT && second.status == StatusCode::CONFLICT)
            || (second.status == StatusCode::NO_CONTENT && first.status == StatusCode::CONFLICT)
    );
    let invalid_role = format!(
        "/api/v1/channels/{channel_id}/permissions/{}",
        Uuid::now_v7()
    );
    assert_eq!(
        call(&api, Method::GET, &invalid_role, None, Some(&owner))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let path = format!("/api/v1/communities/{community}/members/search");
    assert_eq!(
        call(&api, Method::GET, &path, None, Some(&outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &api,
            Method::GET,
            &format!("{path}?status=timed_out"),
            None,
            Some(&member)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let normal = call(
        &api,
        Method::GET,
        &format!("{path}?q=person001"),
        None,
        Some(&member),
    )
    .await;
    assert_eq!(normal.status, StatusCode::OK);
    assert!(normal.json["members"][0]["timed_out"].is_null());
    let first = call(
        &api,
        Method::GET,
        &format!("{path}?q=PERSON&limit=50"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.json["members"].as_array().unwrap().len(), 50);
    let cursor = &first.json["next_cursor"];
    let next = format!(
        "{path}?q=PERSON&limit=50&after_username={}&after_id={}",
        cursor["username"].as_str().unwrap(),
        cursor["id"].as_str().unwrap()
    );
    let second = call(&api, Method::GET, &next, None, Some(&owner)).await;
    let old: std::collections::HashSet<_> = first.json["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(second.json["members"].as_array().unwrap().len(), 50);
    assert!(
        second.json["members"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| !old.contains(v["id"].as_str().unwrap()))
    );
    let by_role = call(
        &api,
        Method::GET,
        &format!("{path}?role_id={role}"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(by_role.json["members"].as_array().unwrap().len(), 2);
    let timed = call(
        &api,
        Method::GET,
        &format!("{path}?status=timed_out"),
        None,
        Some(&owner),
    )
    .await;
    assert_eq!(timed.json["members"].as_array().unwrap().len(), 1);
    assert_eq!(timed.json["members"][0]["username"], "person001");
    assert_eq!(timed.json["members"][0]["timed_out"], true);
    assert_eq!(
        call(
            &api,
            Method::GET,
            &format!("{path}?q=%25"),
            None,
            Some(&owner)
        )
        .await
        .json["members"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        call(
            &api,
            Method::GET,
            &format!("{path}?after_username=person001"),
            None,
            Some(&owner)
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
}
