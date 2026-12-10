//! Rate limits, rotation and duplicate control.

use super::*;

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_webhook_has_its_own_post_budget_and_bad_guesses_are_throttled(pool: PgPool) {
    use rustchat_application::ports::RateLimitRule;
    use rustchat_application::ratelimit::ApiRateLimitConfig;
    let rule = |max| RateLimitRule {
        max,
        window: time::Duration::minutes(1),
    };
    let w = world(
        pool,
        Options {
            api_limits: Some(ApiRateLimitConfig {
                reads_per_user: rule(1000),
                writes_per_user: rule(1000),
                messages_per_user: rule(2),
                creations_per_user: rule(1000),
                unauthenticated_per_ip: rule(3),
            }),
            ..Options::default()
        },
    )
    .await;
    let first = w.create("first").await;
    let second = w.create("second").await;
    let (a, b) = (
        first["url_path"].as_str().unwrap(),
        second["url_path"].as_str().unwrap(),
    );
    assert_eq!(
        w.post(a, json!({"content":"1"})).await.status,
        StatusCode::CREATED
    );
    assert_eq!(
        w.post(a, json!({"content":"2"})).await.status,
        StatusCode::CREATED
    );
    let limited = w.post(a, json!({"content":"3"})).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.code(), "RATE_LIMITED");
    // The other webhook is unaffected.
    assert_eq!(
        w.post(b, json!({"content":"1"})).await.status,
        StatusCode::CREATED
    );
    // Wrong secrets spend the caller's network budget, not the webhook's, and once
    // that is gone the network is told to slow down.
    let id = first["webhook"]["id"].as_str().unwrap();
    let bad = format!("/api/v1/webhooks/{id}/wrong");
    let mut statuses = Vec::new();
    for _ in 0..4 {
        statuses.push(w.post(&bad, json!({"content":"x"})).await.status);
    }
    assert_eq!(statuses[..3], [StatusCode::NOT_FOUND; 3]);
    assert_eq!(statuses[3], StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn rotation_invalidates_old_url_and_explicit_mentions_respect_scope(pool: PgPool) {
    let w = world(pool.clone(), Options::default()).await;
    let hook = w.create("Deploy").await;
    let id = hook["webhook"]["id"].as_str().unwrap();
    let old = hook["url_path"].as_str().unwrap();
    let route = format!("{}/{id}/rotate", w.hooks());
    assert_eq!(
        call(&w.app, Method::POST, &route, None, Some(&w.member))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&w.app, Method::POST, &route, None, Some(&w.outsider))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let rotated = call(&w.app, Method::POST, &route, None, Some(&w.owner)).await;
    assert_eq!(rotated.status, StatusCode::OK);
    let new = rotated.json["url_path"].as_str().unwrap();
    assert_ne!(old, new);
    assert_eq!(
        w.post(old, json!({"content":"old"})).await.status,
        StatusCode::NOT_FOUND
    );
    let me = call(
        &w.app,
        Method::GET,
        "/api/v1/auth/me",
        None,
        Some(&w.member),
    )
    .await;
    let member_id = me.json["user"]["id"].as_str().unwrap();
    let stranger = call(
        &w.app,
        Method::GET,
        "/api/v1/auth/me",
        None,
        Some(&w.outsider),
    )
    .await;
    let outsider_id = stranger.json["user"]["id"].as_str().unwrap();
    assert_eq!(
        w.post(
            new,
            json!({"content":"hello @member","allowed_mentions":[member_id,member_id]})
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let excessive: Vec<uuid::Uuid> = (0..21).map(|_| uuid::Uuid::now_v7()).collect();
    assert_eq!(
        w.post(new, json!({"content":"hello","allowed_mentions":excessive}))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        w.post(
            new,
            json!({"content":"hello @member @outsider","allowed_mentions":[member_id,outsider_id]})
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let history = w.history(&w.member).await;
    assert_eq!(history[0]["mentioned_user_ids"][0], member_id);
    assert_eq!(
        history[0]["mentioned_user_ids"].as_array().unwrap().len(),
        1
    );
    let inbox = call(
        &w.app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&w.member),
    )
    .await;
    assert!(
        inbox.json["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "mention")
    );
    let mention = inbox.json["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "mention")
        .unwrap();
    assert_eq!(mention["actor_webhook_name"], "Deploy");
    let prefs = format!(
        "/api/v1/conversations/{}/notification-preferences",
        w.conversation
    );
    assert_eq!(call(&w.app,Method::PUT,&prefs,Some(json!({"messages_enabled":true,"mentions_enabled":true,"muted":true,"muted_until":null})),Some(&w.member)).await.status,StatusCode::OK);
    assert_eq!(
        w.post(
            new,
            json!({"content":"again @member","allowed_mentions":[member_id]})
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE recipient_id=$1 AND kind='mention'",
    )
    .bind(uuid::Uuid::parse_str(member_id).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let role: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM community_roles WHERE community_id=$1 AND is_default")
            .bind(uuid::Uuid::parse_str(&w.community).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO channel_role_overrides(channel_id,role_id,deny_permissions) VALUES($1,$2,129)",
    )
    .bind(uuid::Uuid::parse_str(&w.channel).unwrap())
    .bind(role)
    .execute(&pool)
    .await
    .unwrap();
    let hidden = w
        .post(
            new,
            json!({"content":"hidden @member","allowed_mentions":[member_id]}),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::CREATED);
    let mentions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_mentions WHERE message_id=$1")
            .bind(uuid::Uuid::parse_str(hidden.json["message_id"].as_str().unwrap()).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(mentions, 0);
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM community_audit_log WHERE event_type='webhook.rotated'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn webhook_duplicates_follow_community_limit_and_are_audited_without_text(pool: PgPool) {
    let w = world(pool.clone(), Options::default()).await;
    let config = json!({"message_limit":0,"new_member_limit":0,"new_member_hours":24,"mention_limit":0,"duplicate_limit":1});
    assert_eq!(
        call(
            &w.app,
            Method::PUT,
            &format!("/api/v1/communities/{}/spam-settings", w.community),
            Some(config),
            Some(&w.owner)
        )
        .await
        .status,
        StatusCode::NO_CONTENT
    );
    let hook = w.create("Bot").await;
    let path = hook["url_path"].as_str().unwrap();
    assert_eq!(
        w.post(path, json!({"content":"example private text"}))
            .await
            .status,
        StatusCode::CREATED
    );
    assert_eq!(
        w.post(path, json!({"content":" EXAMPLE PRIVATE TEXT "}))
            .await
            .status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        w.post(path, json!({"content":"example private text"}))
            .await
            .status,
        StatusCode::TOO_MANY_REQUESTS
    );
    let details: serde_json::Value = sqlx::query_scalar(
        "SELECT details FROM community_audit_log WHERE event_type='spam.webhook_blocked'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!details.to_string().contains("example private text"));
    assert_eq!(details["count"], 2);
}
