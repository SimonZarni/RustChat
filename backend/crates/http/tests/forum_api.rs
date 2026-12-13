//! Forum channels: posts, replies, ordering, closing and who may do what.

mod common;

use axum::{
    Router,
    http::{Method, StatusCode},
};
use common::{Options, Reply, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// A forum channel with an owner (who moderates) and two ordinary members.
struct Forum {
    api: Router,
    community: String,
    channel: String,
    conversation: String,
    owner: String,
    author: String,
    other: String,
}

impl Forum {
    async fn new(pool: PgPool) -> Self {
        let api = app(pool, Options::default());
        let owner = sign_in(&api, "forumowner").await;
        let author = sign_in(&api, "forumauthor").await;
        let other = sign_in(&api, "forumother").await;
        let made = post(&api, &owner, "/api/v1/communities", json!({"name":"Forum"})).await;
        let community = made.json["community"]["id"].as_str().unwrap().to_owned();
        for member in [&author, &other] {
            let path = format!("/api/v1/communities/{community}/invites");
            let invite = post(
                &api,
                &owner,
                &path,
                json!({"ttl_seconds":3600,"max_uses":1}),
            )
            .await;
            let code = json!({"invite_code": invite.json["invite_code"]});
            post(&api, member, "/api/v1/communities/join", code).await;
        }
        let path = format!("/api/v1/communities/{community}/channels");
        let body = json!({"name":"help","channel_type":"forum"});
        let made = post(&api, &owner, &path, body).await;
        assert_eq!(
            made.json["channel"]["channel_type"], "forum",
            "{:?}",
            made.json
        );
        let field = |name: &str| made.json["channel"][name].as_str().unwrap().to_owned();
        Self {
            channel: field("id"),
            conversation: field("conversation_id"),
            community,
            api,
            owner,
            author,
            other,
        }
    }

    fn posts_path(&self) -> String {
        format!("/api/v1/channels/{}/posts", self.channel)
    }

    async fn create(&self, by: &str, title: &str) -> String {
        let body = json!({"client_message_id":Uuid::now_v7(),"title":title,"content":"Body"});
        let made = post(&self.api, by, &self.posts_path(), body).await;
        assert_eq!(made.status, StatusCode::CREATED, "{:?}", made.json);
        made.json["post"]["message"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Sends to the channel's conversation, as a reply when `root` is given.
    async fn send(&self, by: &str, root: Option<&str>) -> Reply {
        let path = format!("/api/v1/conversations/{}/messages", self.conversation);
        let body =
            json!({"client_message_id":Uuid::now_v7(),"thread_root_id":root,"content":"Reply"});
        post(&self.api, by, &path, body).await
    }

    async fn list(&self, by: &str, query: &str) -> Value {
        let path = format!("{}{query}", self.posts_path());
        get(&self.api, by, &path).await.json
    }

    async fn close(&self, by: &str, post_id: &str, closed: bool) -> StatusCode {
        let path = format!("{}/{post_id}/closed", self.posts_path());
        let body = json!({"closed":closed});
        call(&self.api, Method::PUT, &path, Some(body), Some(by))
            .await
            .status
    }
}

async fn post(api: &Router, by: &str, path: &str, body: Value) -> Reply {
    call(api, Method::POST, path, Some(body), Some(by)).await
}

async fn get(api: &Router, by: &str, path: &str) -> Reply {
    call(api, Method::GET, path, None, Some(by)).await
}

fn titles(list: &Value) -> Vec<&str> {
    let posts = list["posts"].as_array().unwrap();
    posts
        .iter()
        .map(|post| post["title"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_reply_moves_a_post_up_the_activity_order(pool: PgPool) {
    let forum = Forum::new(pool).await;
    let first = forum.create(&forum.author, "First").await;
    forum.create(&forum.author, "Second").await;
    assert_eq!(
        titles(&forum.list(&forum.other, "").await),
        ["Second", "First"]
    );

    let reply = forum.send(&forum.other, Some(&first)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    let by_activity = forum.list(&forum.author, "").await;
    assert_eq!(titles(&by_activity), ["First", "Second"]);
    assert_eq!(by_activity["posts"][0]["message"]["reply_count"], 1);
    assert_eq!(by_activity["posts"][0]["unread_count"], 1);
    let newest = forum.list(&forum.author, "?sort=newest").await;
    assert_eq!(titles(&newest), ["Second", "First"]);

    let page = forum.list(&forum.author, "?limit=1").await;
    let cursor = page["next_cursor"].as_str().unwrap();
    let rest = forum
        .list(&forum.author, &format!("?limit=1&before={cursor}"))
        .await;
    assert_eq!(titles(&rest), ["Second"]);
    assert_eq!(rest["next_cursor"], Value::Null);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_a_forum_takes_titles_and_a_forum_requires_one(pool: PgPool) {
    let forum = Forum::new(pool).await;
    let untitled = forum.send(&forum.author, None).await;
    assert_eq!(
        untitled.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:?}",
        untitled.json
    );
    for title in ["", "  ", "two\nlines"] {
        let body = json!({"client_message_id":Uuid::now_v7(),"title":title,"content":"Body"});
        let made = post(&forum.api, &forum.author, &forum.posts_path(), body).await;
        assert_eq!(made.status, StatusCode::UNPROCESSABLE_ENTITY, "{title:?}");
    }
    let path = format!("/api/v1/communities/{}/channels", forum.community);
    let text = post(&forum.api, &forum.owner, &path, json!({"name":"chat"})).await;
    let channel = text.json["channel"]["id"].as_str().unwrap();
    let body = json!({"client_message_id":Uuid::now_v7(),"title":"Title","content":"Body"});
    let path = format!("/api/v1/channels/{channel}/posts");
    let made = post(&forum.api, &forum.author, &path, body).await;
    assert_eq!(made.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_retried_post_is_not_created_twice(pool: PgPool) {
    let forum = Forum::new(pool).await;
    let mut body = json!({"client_message_id":Uuid::now_v7(),"title":"Once","content":"Body"});
    let first = post(&forum.api, &forum.author, &forum.posts_path(), body.clone()).await;
    let again = post(&forum.api, &forum.author, &forum.posts_path(), body.clone()).await;
    assert_eq!(
        first.json["post"]["message"]["id"],
        again.json["post"]["message"]["id"]
    );
    body["title"] = json!("Changed");
    let changed = post(&forum.api, &forum.author, &forum.posts_path(), body).await;
    assert_eq!(changed.status, StatusCode::CONFLICT, "{:?}", changed.json);
    assert_eq!(titles(&forum.list(&forum.author, "").await), ["Once"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn closing_stops_replies_and_a_moderator_close_holds(pool: PgPool) {
    let forum = Forum::new(pool.clone()).await;
    let (owner, author, other) = (&forum.owner, &forum.author, &forum.other);
    let id = forum.create(author, "Question").await;

    assert_eq!(forum.close(other, &id, true).await, StatusCode::NOT_FOUND);
    assert_eq!(forum.close(author, &id, true).await, StatusCode::NO_CONTENT);
    let refused = forum.send(other, Some(&id)).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{:?}", refused.json);
    assert_eq!(refused.json["error"]["code"], "POST_CLOSED");
    assert_eq!(
        forum.close(author, &id, false).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        forum.send(other, Some(&id)).await.status,
        StatusCode::CREATED
    );

    assert_eq!(forum.close(owner, &id, true).await, StatusCode::NO_CONTENT);
    assert_eq!(forum.close(author, &id, false).await, StatusCode::NOT_FOUND);
    let listed = forum.list(author, "").await;
    assert_eq!(listed["posts"][0]["closed"], true);
    assert_eq!(listed["posts"][0]["can_close"], false);
    assert_eq!(forum.close(owner, &id, false).await, StatusCode::NO_CONTENT);

    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM community_audit_log WHERE event_type LIKE 'forum.%' ORDER BY created_at, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audited, ["forum.post_closed", "forum.post_reopened"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn outsiders_see_nothing_and_deleting_removes_the_title(pool: PgPool) {
    let forum = Forum::new(pool).await;
    let outsider = sign_in(&forum.api, "forumoutsider").await;
    let kept = forum.create(&forum.author, "Secret title").await;
    let gone = forum.create(&forum.author, "No replies").await;
    let hidden = get(&forum.api, &outsider, &forum.posts_path()).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let one = format!("{}/{kept}", forum.posts_path());
    assert_eq!(
        get(&forum.api, &outsider, &one).await.status,
        StatusCode::NOT_FOUND
    );

    assert_eq!(
        forum.send(&forum.other, Some(&kept)).await.status,
        StatusCode::CREATED
    );
    for id in [&kept, &gone] {
        let path = format!("/api/v1/conversations/{}/messages/{id}", forum.conversation);
        let deleted = call(&forum.api, Method::DELETE, &path, None, Some(&forum.author)).await;
        assert_eq!(deleted.status, StatusCode::OK, "{:?}", deleted.json);
    }
    // The post with replies stays, without its words; the other is gone.
    assert_eq!(
        titles(&forum.list(&forum.other, "").await),
        ["Deleted post"]
    );
}
