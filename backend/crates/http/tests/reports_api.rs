//! Community report authorization and review through the real router.
mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn report_pages_filters_and_bulk_resolution_are_scoped_and_atomic(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = register(&app, "queueowner").await;
    register(&app, "queueoutsider").await;
    let owner_cookie = sign_in_existing(&app, "queueowner").await;
    let outsider_cookie = sign_in_existing(&app, "queueoutsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Queue"})),
        Some(&owner_cookie),
    )
    .await;
    let community_id = community.json["community"]["id"].as_str().unwrap();
    let community_uuid = Uuid::parse_str(community_id).unwrap();
    let owner_uuid = Uuid::parse_str(owner.json["user"]["id"].as_str().unwrap()).unwrap();
    sqlx::query("INSERT INTO community_reports(id,community_id,reporter_id,target_user_id,target_kind,reason,created_at) SELECT gen_random_uuid(),$1,$2,$2,CASE WHEN n%2=0 THEN 'user' ELSE 'message' END,'test',now() FROM generate_series(1,110) n")
        .bind(community_uuid).bind(owner_uuid).execute(&pool).await.unwrap();
    let path = format!("/api/v1/communities/{community_id}/reports");
    let mut cursor = None;
    let mut ids = Vec::new();
    loop {
        let url = match &cursor {
            Some(c) => format!("{path}?limit=40&after={c}"),
            None => format!("{path}?limit=40"),
        };
        let page = call(&app, Method::GET, &url, None, Some(&owner_cookie)).await;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.json);
        ids.extend(
            page.json["reports"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_owned()),
        );
        cursor = page.json["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 110);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        110
    );
    let filtered = call(
        &app,
        Method::GET,
        &format!("{path}?kind=user&limit=100"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(filtered.json["reports"].as_array().unwrap().len(), 55);
    for query in [
        "status=invalid",
        "kind=invalid",
        "after=bad",
        "limit=0",
        "limit=101",
    ] {
        assert_eq!(
            call(
                &app,
                Method::GET,
                &format!("{path}?{query}"),
                None,
                Some(&owner_cookie)
            )
            .await
            .status,
            StatusCode::BAD_REQUEST
        );
    }
    let bulk = format!("{path}/bulk-resolve");
    let body = json!({"report_ids":[ids[0],ids[1]],"resolution":"Reviewed"});
    assert_eq!(
        call(
            &app,
            Method::POST,
            &bulk,
            Some(body.clone()),
            Some(&outsider_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &bulk,
            Some(json!({"report_ids":[ids[0],Uuid::now_v7()],"resolution":"Reviewed"})),
            Some(&owner_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, Method::POST, &bulk, Some(body), Some(&owner_cookie))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let resolved = call(
        &app,
        Method::GET,
        &format!("{path}?status=resolved"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(resolved.json["reports"].as_array().unwrap().len(), 2);
    let audit_count: i64 = sqlx::query_scalar("SELECT count(*) FROM community_audit_log WHERE community_id=$1 AND event_type='report.resolved'").bind(community_uuid).fetch_one(&pool).await.unwrap();
    assert_eq!(audit_count, 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn reports_are_scoped_and_only_managers_can_review_and_resolve(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = register(&app, "owner").await;
    let member = register(&app, "member").await;
    let outsider = register(&app, "outsider").await;
    let owner_id = owner.json["user"]["id"].as_str().unwrap();
    let outsider_id = outsider.json["user"]["id"].as_str().unwrap();
    assert_eq!(member.status, StatusCode::CREATED);
    let owner_cookie = sign_in_existing(&app, "owner").await;
    let member_cookie = sign_in_existing(&app, "member").await;
    let outsider_cookie = sign_in_existing(&app, "outsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Test community"})),
        Some(&owner_cookie),
    )
    .await;
    let id = community.json["community"]["id"].as_str().unwrap();
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":5})),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(
        call(
            &app,
            Method::POST,
            "/api/v1/communities/join",
            Some(json!({"invite_code":invite.json["invite_code"]})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::OK
    );
    let path = format!("/api/v1/communities/{id}/reports");
    assert_eq!(
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"target_user_id":owner_id,"reason":"abuse"})),
            Some(&outsider_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"target_user_id":outsider_id,"reason":"abuse"})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"target_user_id":owner_id,"reason":"  "})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(call(&app, Method::POST, &path, Some(json!({"target_user_id":owner_id,"target_message_id":Uuid::now_v7(),"reason":"abuse"})), Some(&member_cookie)).await.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"target_user_id":owner_id,"reason":"abuse"})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&member_cookie))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&outsider_cookie))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let page = call(&app, Method::GET, &path, None, Some(&owner_cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    let report = page.json["reports"][0]["id"].as_str().unwrap();
    let resolution = format!("{path}/{report}/resolve");
    assert_eq!(
        call(
            &app,
            Method::POST,
            &resolution,
            Some(json!({"resolution":"reviewed"})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &resolution,
            Some(json!({"resolution":"reviewed"})),
            Some(&owner_cookie)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            Method::POST,
            &resolution,
            Some(json!({"resolution":"again"})),
            Some(&owner_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert!(
        call(&app, Method::GET, &path, None, Some(&owner_cookie))
            .await
            .json["reports"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let audit = call(
        &app,
        Method::GET,
        &format!("/api/v1/communities/{id}/audit"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(audit.json["events"][0]["event_type"], "report.resolved");

    let channel = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{id}/channels"),
        Some(json!({"name":"chat"})),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(channel.status, StatusCode::CREATED, "{:?}", channel.json);
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let sent = call(
        &app,
        Method::POST,
        &format!("/api/v1/conversations/{conversation}/messages"),
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"reported content"})),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.json);
    let message = sent.json["message"]["id"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"target_message_id":message,"reason":"spam"})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let page = call(&app, Method::GET, &path, None, Some(&owner_cookie)).await;
    assert_eq!(
        page.json["reports"][0]["message_content"],
        "reported content"
    );
    assert_eq!(page.json["reports"][0]["channel_name"], "chat");
    let history_path = format!("/api/v1/communities/{id}/members/{owner_id}/moderation-history");
    assert_eq!(
        call(
            &app,
            Method::GET,
            &history_path,
            None,
            Some(&outsider_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, Method::GET, &history_path, None, Some(&member_cookie))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let history = call(&app, Method::GET, &history_path, None, Some(&owner_cookie)).await;
    assert_eq!(history.status, StatusCode::OK, "{:?}", history.json);
    assert!(
        history.json["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event_type"] == "report.created")
    );
    assert!(!history.json.to_string().contains("reported content"));
    assert_eq!(
        page.json["reports"][0]["evidence_content"],
        "reported content"
    );
    let message_path = format!("/api/v1/conversations/{conversation}/messages/{message}");
    assert_eq!(
        call(
            &app,
            Method::PATCH,
            &message_path,
            Some(json!({"content":"edited content"})),
            Some(&owner_cookie)
        )
        .await
        .status,
        StatusCode::OK
    );
    let edited = call(&app, Method::GET, &path, None, Some(&owner_cookie)).await;
    assert_eq!(
        edited.json["reports"][0]["message_content"],
        "edited content"
    );
    assert_eq!(
        edited.json["reports"][0]["evidence_content"],
        "reported content"
    );
    assert_eq!(
        call(
            &app,
            Method::DELETE,
            &message_path,
            None,
            Some(&owner_cookie)
        )
        .await
        .status,
        StatusCode::OK
    );
    let deleted = call(&app, Method::GET, &path, None, Some(&owner_cookie)).await;
    assert!(deleted.json["reports"][0]["message_content"].is_null());
    assert_eq!(
        deleted.json["reports"][0]["evidence_content"],
        "reported content"
    );
    let community_uuid = Uuid::parse_str(id).unwrap();
    let member_uuid = Uuid::parse_str(member.json["user"]["id"].as_str().unwrap()).unwrap();
    let role = Uuid::now_v7();
    sqlx::query("INSERT INTO community_roles(id,community_id,name,position,permissions) VALUES($1,$2,'Reviewer',1000,16)").bind(role).bind(community_uuid).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO community_member_roles(community_id,user_id,role_id) VALUES($1,$2,$3)",
    )
    .bind(community_uuid)
    .bind(member_uuid)
    .bind(role)
    .execute(&pool)
    .await
    .unwrap();
    let hidden_channel = Uuid::parse_str(channel.json["channel"]["id"].as_str().unwrap()).unwrap();
    sqlx::query(
        "INSERT INTO channel_role_overrides(channel_id,role_id,deny_permissions) VALUES($1,$2,129)",
    )
    .bind(hidden_channel)
    .bind(role)
    .execute(&pool)
    .await
    .unwrap();
    let restricted = call(&app, Method::GET, &path, None, Some(&member_cookie)).await;
    assert_eq!(restricted.status, StatusCode::OK);
    assert!(restricted.json["reports"][0]["evidence_content"].is_null());
    sqlx::query("UPDATE community_reports SET created_at=now()-interval '91 days' WHERE target_message_id=$1").bind(Uuid::parse_str(message).unwrap()).execute(&pool).await.unwrap();
    let expired = call(&app, Method::GET, &path, None, Some(&owner_cookie)).await;
    assert!(expired.json["reports"][0]["evidence_content"].is_null());
    assert_eq!(
        rustchat_infrastructure::postgres::PgCommunityRepository::new(pool.clone())
            .cleanup_expired_report_evidence()
            .await
            .unwrap(),
        1
    );
    let retained: Option<String> = sqlx::query_scalar(
        "SELECT evidence_content FROM community_reports WHERE target_message_id=$1",
    )
    .bind(Uuid::parse_str(message).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(retained.is_none());
    let roles = call(
        &app,
        Method::GET,
        &format!("/api/v1/communities/{id}/roles"),
        None,
        Some(&owner_cookie),
    )
    .await;
    let everyone = roles.json["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["is_default"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let channel_id = channel.json["channel"]["id"].as_str().unwrap();
    let denied = call(
        &app,
        Method::PUT,
        &format!("/api/v1/channels/{channel_id}/permissions/{everyone}"),
        Some(json!({"allow":0,"deny":129})),
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(denied.status, StatusCode::NO_CONTENT, "{:?}", denied.json);
    assert_eq!(
        call(
            &app,
            Method::POST,
            &path,
            Some(json!({"target_message_id":message,"reason":"spam"})),
            Some(&member_cookie)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn moderation_history_pages_and_filters_to_the_requested_member_and_community(pool: PgPool) {
    let app = app(pool.clone(), Options::default());
    let owner = register(&app, "histowner").await;
    let member = register(&app, "histmember").await;
    let outsider = register(&app, "histoutsider").await;
    let owner_cookie = sign_in_existing(&app, "histowner").await;
    let outsider_cookie = sign_in_existing(&app, "histoutsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"History"})),
        Some(&owner_cookie),
    )
    .await;
    let community_id =
        Uuid::parse_str(community.json["community"]["id"].as_str().unwrap()).unwrap();
    let target = Uuid::parse_str(member.json["user"]["id"].as_str().unwrap()).unwrap();
    let other = Uuid::parse_str(outsider.json["user"]["id"].as_str().unwrap()).unwrap();
    let actor = Uuid::parse_str(owner.json["user"]["id"].as_str().unwrap()).unwrap();
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) SELECT gen_random_uuid(),$1,$2,'member.timed_out',jsonb_build_object('user_id',$3::uuid),now() FROM generate_series(1,105)").bind(community_id).bind(actor).bind(target).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES(gen_random_uuid(),$1,$2,'member.banned',jsonb_build_object('user_id',$3::uuid),now())").bind(community_id).bind(actor).bind(other).execute(&pool).await.unwrap();
    let path = format!("/api/v1/communities/{community_id}/members/{target}/moderation-history");
    assert_eq!(
        call(&app, Method::GET, &path, None, Some(&outsider_cookie))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let mut cursor = None;
    let mut ids = Vec::new();
    loop {
        let query = match cursor {
            Some(ref c) => format!("{path}?limit=30&before={c}"),
            None => format!("{path}?limit=30"),
        };
        let page = call(&app, Method::GET, &query, None, Some(&owner_cookie)).await;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.json);
        for entry in page.json["entries"].as_array().unwrap() {
            assert_eq!(entry["event_type"], "member.timed_out");
            ids.push(entry["id"].as_str().unwrap().to_owned());
        }
        cursor = page.json["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 105);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        105
    );
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES(gen_random_uuid(),$1,$2,'spam.message_blocked',jsonb_build_object('conversation_id','hidden-channel','reason','duplicate','count',2),now()+interval '1 second')").bind(community_id).bind(target).execute(&pool).await.unwrap();
    let first = call(
        &app,
        Method::GET,
        &format!("{path}?limit=1"),
        None,
        Some(&owner_cookie),
    )
    .await;
    assert_eq!(
        first.json["entries"][0]["event_type"],
        "spam.message_blocked"
    );
    assert_eq!(first.json["entries"][0]["details"]["count"], 2);
    assert!(
        first.json["entries"][0]["details"]
            .get("conversation_id")
            .is_none()
    );
    assert_eq!(
        call(
            &app,
            Method::GET,
            &format!("{path}?before=bad"),
            None,
            Some(&owner_cookie)
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
}
