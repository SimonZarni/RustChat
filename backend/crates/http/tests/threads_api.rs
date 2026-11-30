mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn thread_api_enforces_scope_and_preserves_quote_replies(pool: PgPool) {
    let api = app(pool, Options::default());
    let owner = sign_in(&api, "threadapiowner").await;
    let outsider = sign_in(&api, "threadapistranger").await;
    let community = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Thread API"})),
        Some(&owner),
    )
    .await;
    let community = community.json["community"]["id"].as_str().unwrap();
    let channel = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{community}/channels"),
        Some(json!({"name":"chat"})),
        Some(&owner),
    )
    .await;
    let conversation = channel.json["channel"]["conversation_id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let root = call(
        &api,
        Method::POST,
        &messages,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"root"})),
        Some(&owner),
    )
    .await;
    assert_eq!(root.status, StatusCode::CREATED);
    let root = root.json["message"]["id"].as_str().unwrap();
    let key = Uuid::now_v7();
    let reply = json!({"client_message_id":key,"content":"thread reply","thread_root_id":root});
    let created = call(
        &api,
        Method::POST,
        &messages,
        Some(reply.clone()),
        Some(&owner),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
    assert_eq!(created.json["message"]["thread_root_id"], root);
    let id = created.json["message"]["id"].as_str().unwrap();
    assert_eq!(
        call(&api, Method::POST, &messages, Some(reply), Some(&owner))
            .await
            .json["message"]["id"],
        id
    );
    let path = format!("{messages}/{root}/thread");
    let thread = call(&api, Method::GET, &path, None, Some(&owner)).await;
    assert_eq!(thread.status, StatusCode::OK);
    assert_eq!(thread.json["root"]["reply_count"], 1);
    assert_eq!(thread.json["replies"][0]["id"], id);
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
            &format!("{messages}/{id}/thread"),
            None,
            Some(&owner)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let history = call(&api, Method::GET, &messages, None, Some(&owner)).await;
    assert_eq!(history.json["messages"].as_array().unwrap().len(), 1);
    let quoted = call(&api, Method::POST, &messages, Some(json!({"client_message_id":Uuid::now_v7(),"content":"quote","reply_to_message_id":root})), Some(&owner)).await;
    assert_eq!(quoted.status, StatusCode::CREATED);
    assert!(quoted.json["message"]["thread_root_id"].is_null());
    assert_eq!(
        call(&api, Method::GET, &messages, None, Some(&owner))
            .await
            .json["messages"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
