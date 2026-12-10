//! Thread behaviour beyond the basic round trip: scope and IDOR checks,
//! reply counts, paging, notifications, per-thread unread state, search and
//! the realtime payload.

mod following;
mod replies;
mod spam;

#[path = "../common/mod.rs"]
mod common;

use axum::{Router, http::Method, http::StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct World {
    app: Router,
    owner: String,
    alice: String,
    bob: String,
    outsider: String,
    community: String,
    channel: String,
    conversation: String,
}

async fn world(pool: PgPool) -> World {
    let app = app(pool, Options::default());
    for name in ["owner", "alice", "bob", "outsider"] {
        register(&app, name).await;
    }
    let owner = sign_in_existing(&app, "owner").await;
    let alice = sign_in_existing(&app, "alice").await;
    let bob = sign_in_existing(&app, "bob").await;
    let outsider = sign_in_existing(&app, "outsider").await;
    let community = call(
        &app,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Threads"})),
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
    for member in [&alice, &bob] {
        let joined = call(
            &app,
            Method::POST,
            "/api/v1/communities/join",
            Some(json!({"invite_code":invite.json["invite_code"]})),
            Some(member),
        )
        .await;
        assert_eq!(joined.status, StatusCode::OK);
    }
    let channel = call(
        &app,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"general"})),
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
        alice,
        bob,
        outsider,
    }
}

impl World {
    fn messages(&self) -> String {
        format!("/api/v1/conversations/{}/messages", self.conversation)
    }

    async fn send(&self, who: &str, content: &str, root: Option<&str>) -> Value {
        let mut body = json!({"client_message_id":Uuid::now_v7(),"content":content});
        if let Some(root) = root {
            body["thread_root_id"] = json!(root);
        }
        let reply = call(
            &self.app,
            Method::POST,
            &self.messages(),
            Some(body),
            Some(who),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
        reply.json["message"].clone()
    }

    async fn kinds(&self, who: &str) -> Vec<String> {
        let inbox = call(
            &self.app,
            Method::GET,
            "/api/v1/notifications",
            None,
            Some(who),
        )
        .await;
        inbox.json["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["kind"].as_str().unwrap().to_owned())
            // Community join events are unrelated noise here.
            .filter(|kind| kind != "community_event")
            .collect()
    }

    async fn history(&self, who: &str) -> Value {
        call(&self.app, Method::GET, &self.messages(), None, Some(who))
            .await
            .json
    }
}
