mod common;

use axum::{Router, http::Method, http::StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;

struct World {
    app: Router,
    owner: String,
    member: String,
    outsider: String,
    community: String,
    channel: String,
    conversation: String,
}

async fn world(pool: PgPool, options: Options) -> World {
    let app = app(pool, options);
    for name in ["owner", "member", "outsider"] {
        register(&app, name).await;
    }
    let owner = sign_in_existing(&app, "owner").await;
    let member = sign_in_existing(&app, "member").await;
    let outsider = sign_in_existing(&app, "outsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Hooks"})),
        Some(&owner),
    )
    .await
    .json["community"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let invite = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/invites"),
        Some(json!({"ttl_seconds":3600,"max_uses":10})),
        Some(&owner),
    )
    .await;
    let joined = call(
        &app,
        Method::POST,
        "/api/v1/communities/join",
        Some(json!({"invite_code":invite.json["invite_code"]})),
        Some(&member),
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK);
    let channel = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"alerts"})),
        Some(&owner),
    )
    .await;
    World {
        community,
        channel: channel.json["channel"]["id"].as_str().unwrap().to_owned(),
        conversation: channel.json["channel"]["conversation_id"]
            .as_str()
            .unwrap()
            .to_owned(),
        app,
        owner,
        member,
        outsider,
    }
}

impl World {
    fn hooks(&self) -> String {
        format!(
            "/api/v1/communities/{}/channels/{}/webhooks",
            self.community, self.channel
        )
    }

    async fn create(&self, name: &str) -> Value {
        let reply = call(
            &self.app,
            Method::POST,
            &self.hooks(),
            Some(json!({"name":name})),
            Some(&self.owner),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
        reply.json
    }

    async fn history(&self, cookie: &str) -> Vec<Value> {
        let reply = call(
            &self.app,
            Method::GET,
            &format!("/api/v1/conversations/{}/messages", self.conversation),
            None,
            Some(cookie),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json["messages"].as_array().unwrap().clone()
    }

    async fn post(&self, path: &str, body: Value) -> common::Reply {
        // A webhook caller is another system: no session cookie.
        call(&self.app, Method::POST, path, Some(body), None).await
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn managers_create_list_and_delete_webhooks_and_the_secret_is_shown_once(pool: PgPool) {
    let w = world(pool.clone(), Options::default()).await;
    let created = w.create("  Deploy bot  ").await;
    let token = created["token"].as_str().unwrap();
    let id = created["webhook"]["id"].as_str().unwrap();
    assert_eq!(created["webhook"]["name"], "Deploy bot");
    assert_eq!(
        created["url_path"],
        format!("/api/v1/webhooks/{id}/{token}")
    );
    assert!(token.len() >= 32);

    let listed = call(&w.app, Method::GET, &w.hooks(), None, Some(&w.owner)).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json["webhooks"][0]["id"], id);
    assert!(
        !listed.json.to_string().contains(token),
        "the secret must not be listed"
    );

    // Only a digest is stored.
    let stored: Vec<u8> = sqlx::query_scalar("SELECT token_digest FROM channel_webhooks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored.len(), 32);
    assert_ne!(stored, token.as_bytes());

    let removed = call(
        &w.app,
        Method::DELETE,
        &format!("{}/{id}", w.hooks()),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    let again = call(
        &w.app,
        Method::DELETE,
        &format!("{}/{id}", w.hooks()),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let listed = call(&w.app, Method::GET, &w.hooks(), None, Some(&w.owner)).await;
    assert!(listed.json["webhooks"].as_array().unwrap().is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_channel_managers_can_manage_webhooks(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let id = created["webhook"]["id"].as_str().unwrap();
    for cookie in [&w.member, &w.outsider] {
        let create = call(
            &w.app,
            Method::POST,
            &w.hooks(),
            Some(json!({"name":"mine"})),
            Some(cookie),
        )
        .await;
        assert_eq!(create.status, StatusCode::NOT_FOUND);
        let list = call(&w.app, Method::GET, &w.hooks(), None, Some(cookie)).await;
        assert_eq!(list.status, StatusCode::NOT_FOUND);
        let delete = call(
            &w.app,
            Method::DELETE,
            &format!("{}/{id}", w.hooks()),
            None,
            Some(cookie),
        )
        .await;
        assert_eq!(delete.status, StatusCode::NOT_FOUND);
    }
    let signed_out = call(&w.app, Method::GET, &w.hooks(), None, None).await;
    assert_eq!(signed_out.status, StatusCode::UNAUTHORIZED);
    // The webhook is still there.
    let list = call(&w.app, Method::GET, &w.hooks(), None, Some(&w.owner)).await;
    assert_eq!(list.json["webhooks"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn names_are_validated_and_only_text_channels_can_have_webhooks(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    for name in ["", "   ", "x".repeat(81).as_str(), "line\nbreak"] {
        let reply = call(
            &w.app,
            Method::POST,
            &w.hooks(),
            Some(json!({"name":name})),
            Some(&w.owner),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "name {name:?}"
        );
    }
    let voice = call(
        &w.app,
        Method::POST,
        &format!("/api/v1/communities/{}/channels", w.community),
        Some(json!({"name":"hangout","channel_type":"voice"})),
        Some(&w.owner),
    )
    .await;
    let voice_id = voice.json["channel"]["id"].as_str().unwrap();
    let reply = call(
        &w.app,
        Method::POST,
        &format!(
            "/api/v1/communities/{}/channels/{voice_id}/webhooks",
            w.community
        ),
        Some(json!({"name":"bot"})),
        Some(&w.owner),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_post_appears_in_the_channel_as_the_webhook_and_can_be_searched(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let path = created["url_path"].as_str().unwrap();

    let first = w.post(path, json!({"content":"build 41 passed"})).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.json);
    assert_eq!(first.json["sequence"], 1);
    let second = w.post(path, json!({"content":"build 42 failed"})).await;
    assert_eq!(second.json["sequence"], 2);

    for cookie in [&w.owner, &w.member] {
        let history = w.history(cookie).await;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0]["content"], "build 42 failed");
        assert_eq!(history[0]["sender_id"], Value::Null);
        assert_eq!(history[0]["webhook_name"], "Deploy bot");
        assert_eq!(history[0]["mentioned_user_ids"], json!([]));
    }
    // Someone who cannot read the channel sees nothing.
    let hidden = call(
        &w.app,
        Method::GET,
        &format!("/api/v1/conversations/{}/messages", w.conversation),
        None,
        Some(&w.outsider),
    )
    .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);

    let found = call(
        &w.app,
        Method::GET,
        "/api/v1/search/messages?q=build%2041",
        None,
        Some(&w.member),
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{:?}", found.json);
    let hits = found.json["results"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["sender_id"], Value::Null);
    assert_eq!(hits[0]["sender_username"], "Deploy bot");

    let listed = call(&w.app, Method::GET, &w.hooks(), None, Some(&w.owner)).await;
    assert!(listed.json["webhooks"][0]["last_used_at"].is_string());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_webhook_post_is_delivered_to_realtime_subscribers(pool: PgPool) {
    let w = world(pool.clone(), Options::default()).await;
    let created = w.create("Deploy bot").await;
    let reply = w
        .post(
            created["url_path"].as_str().unwrap(),
            json!({"content":"hello"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    // The outbox row carries the event the dispatcher publishes.
    let payload: Value = sqlx::query_scalar(
        "SELECT payload FROM outbox_events WHERE event_type = 'message.created' ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(payload["payload"]["sender_id"], Value::Null);
    assert_eq!(payload["payload"]["webhook_name"], "Deploy bot");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_bad_secret_looks_the_same(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let id = created["webhook"]["id"].as_str().unwrap();
    let token = created["token"].as_str().unwrap();
    let body = json!({"content":"hi"});
    let unknown = uuid::Uuid::now_v7();
    let attempts = [
        format!("/api/v1/webhooks/{id}/wrong-secret"),
        format!("/api/v1/webhooks/{id}/{}", "x".repeat(500)),
        format!("/api/v1/webhooks/{unknown}/{token}"),
        format!("/api/v1/webhooks/not-a-uuid/{token}"),
        format!("/api/v1/webhooks/{id}/{}", token.to_uppercase()),
    ];
    let mut bodies = Vec::new();
    for path in &attempts {
        let reply = w.post(path, body.clone()).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        bodies.push(reply.json);
    }
    assert!(bodies.windows(2).all(|pair| pair[0] == pair[1]));
    assert!(w.history(&w.owner).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_deleted_webhook_stops_working_but_its_messages_keep_their_name(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let path = created["url_path"].as_str().unwrap().to_owned();
    assert_eq!(
        w.post(&path, json!({"content":"before"})).await.status,
        StatusCode::CREATED
    );
    let id = created["webhook"]["id"].as_str().unwrap();
    call(
        &w.app,
        Method::DELETE,
        &format!("{}/{id}", w.hooks()),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(
        w.post(&path, json!({"content":"after"})).await.status,
        StatusCode::NOT_FOUND
    );
    let history = w.history(&w.member).await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["webhook_name"], "Deploy bot");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn deleting_the_channel_removes_the_webhook(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let removed = call(
        &w.app,
        Method::DELETE,
        &format!("/api/v1/communities/{}/channels/{}", w.community, w.channel),
        None,
        Some(&w.owner),
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{:?}", removed.json);
    assert_eq!(
        w.post(
            created["url_path"].as_str().unwrap(),
            json!({"content":"hi"})
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn content_is_validated_and_mentions_do_not_notify(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let path = created["url_path"].as_str().unwrap();
    for body in [
        json!({"content":""}),
        json!({"content":"   "}),
        json!({"content":"x".repeat(20_000)}),
        json!({"content":"hi","username":"someone else"}),
        json!({}),
        json!({"content": 5}),
    ] {
        let reply = w.post(path, body.clone()).await;
        assert!(
            reply.status == StatusCode::UNPROCESSABLE_ENTITY
                || reply.status == StatusCode::BAD_REQUEST,
            "{body}: {}",
            reply.status
        );
    }
    let oversize = w.post(path, json!({"content":"y".repeat(70_000)})).await;
    assert_eq!(oversize.status, StatusCode::PAYLOAD_TOO_LARGE);

    let mention = w.post(path, json!({"content":"@member look"})).await;
    assert_eq!(mention.status, StatusCode::CREATED);
    let history = w.history(&w.member).await;
    assert_eq!(history[0]["mentioned_user_ids"], json!([]));
    let inbox = call(
        &w.app,
        Method::GET,
        "/api/v1/notifications",
        None,
        Some(&w.member),
    )
    .await;
    // Community events may be in the inbox; a mention or direct message must not be.
    let kinds: Vec<&str> = inbox.json["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap())
        .collect();
    assert!(
        !kinds
            .iter()
            .any(|kind| matches!(*kind, "mention" | "direct_message")),
        "{kinds:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn people_cannot_edit_or_react_as_the_author_but_moderators_can_delete(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let path = created["url_path"].as_str().unwrap();
    w.post(path, json!({"content":"alert"})).await;
    let message = w.history(&w.owner).await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let url = format!(
        "/api/v1/conversations/{}/messages/{message}",
        w.conversation
    );
    let edit = call(
        &w.app,
        Method::PATCH,
        &url,
        Some(json!({"content":"changed"})),
        Some(&w.member),
    )
    .await;
    assert_eq!(edit.status, StatusCode::NOT_FOUND);
    let delete = call(&w.app, Method::DELETE, &url, None, Some(&w.member)).await;
    assert_eq!(delete.status, StatusCode::NOT_FOUND);
    // The owner moderates the channel.
    let delete = call(&w.app, Method::DELETE, &url, None, Some(&w.owner)).await;
    assert_eq!(delete.status, StatusCode::OK, "{:?}", delete.json);
    assert_eq!(w.history(&w.member).await[0]["content"], "[deleted]");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn creating_and_deleting_are_audited(pool: PgPool) {
    let w = world(pool, Options::default()).await;
    let created = w.create("Deploy bot").await;
    let id = created["webhook"]["id"].as_str().unwrap();
    call(
        &w.app,
        Method::DELETE,
        &format!("{}/{id}", w.hooks()),
        None,
        Some(&w.owner),
    )
    .await;
    let audit = call(
        &w.app,
        Method::GET,
        &format!("/api/v1/communities/{}/audit", w.community),
        None,
        Some(&w.owner),
    )
    .await;
    let events = audit.json["events"].as_array().unwrap();
    assert_eq!(events[0]["event_type"], "webhook.deleted");
    assert_eq!(events[1]["event_type"], "webhook.created");
    assert_eq!(events[1]["details"]["name"], "Deploy bot");
    assert!(
        !audit
            .json
            .to_string()
            .contains(created["token"].as_str().unwrap()),
        "the secret must never be written to the audit log"
    );
}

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
