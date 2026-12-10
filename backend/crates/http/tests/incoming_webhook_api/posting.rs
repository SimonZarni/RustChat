//! Posting through a webhook.

use super::*;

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
