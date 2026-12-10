mod posting;
mod protection;

#[path = "../common/mod.rs"]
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
