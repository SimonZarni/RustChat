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
    let app = app(pool, Options::default());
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
