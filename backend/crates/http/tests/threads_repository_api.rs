mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, register, sign_in_existing};
use rustchat_application::{
    messages::{MessageConfig, MessageService},
    ports::ThreadMessageRequest,
};
use rustchat_domain::{
    identity::{ConversationId, MessageId, UserId},
    message::MessageContent,
};
use rustchat_infrastructure::{MIGRATOR, postgres::PgMessageRepository};
use serde_json::json;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn thread_replies_are_scoped_idempotent_and_keep_channel_history_separate(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let owner_reg = register(&api, "threadowner").await;
    let member_reg = register(&api, "threadmember").await;
    let owner_id =
        UserId::from_uuid(Uuid::parse_str(owner_reg.json["user"]["id"].as_str().unwrap()).unwrap());
    let member_id = UserId::from_uuid(
        Uuid::parse_str(member_reg.json["user"]["id"].as_str().unwrap()).unwrap(),
    );
    let owner = sign_in_existing(&api, "threadowner").await;
    let member = sign_in_existing(&api, "threadmember").await;
    let community = call(
        &api,
        Method::POST,
        "/api/v1/communities",
        Some(json!({"name":"Threads"})),
        Some(&owner),
    )
    .await;
    let id = community.json["community"]["id"].as_str().unwrap();
    let invite = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{id}/invites"),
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
    let channel = call(
        &api,
        Method::POST,
        &format!("/api/v1/communities/{id}/channels"),
        Some(json!({"name":"chat"})),
        Some(&owner),
    )
    .await;
    let conversation = ConversationId::from_uuid(
        Uuid::parse_str(channel.json["channel"]["conversation_id"].as_str().unwrap()).unwrap(),
    );
    let path = format!("/api/v1/conversations/{}/messages", conversation.as_uuid());
    let root = call(
        &api,
        Method::POST,
        &path,
        Some(json!({"client_message_id":Uuid::now_v7(),"content":"root"})),
        Some(&owner),
    )
    .await;
    let root = MessageId::from_uuid(
        Uuid::parse_str(root.json["message"]["id"].as_str().unwrap()).unwrap(),
    );
    let service = MessageService::new(
        Arc::new(PgMessageRepository::new(pool.clone())),
        MessageConfig { max_page_size: 100 },
    );
    let client_id = MessageId::new();
    let request = || ThreadMessageRequest {
        draft_clear: None,
        caller: member_id,
        conversation,
        client_message_id: client_id,
        reply_to_message_id: None,
        thread_root_id: Some(root),
        also_in_channel: false,
        post_title: None,
        content: MessageContent::parse("thread reply".to_owned()).unwrap(),
        attachments: vec![],
    };
    let reply = service.send_thread_message(request()).await.unwrap();
    assert_eq!(reply.thread_root_id, Some(root));
    assert_eq!(
        service.send_thread_message(request()).await.unwrap().id,
        reply.id
    );
    let page = service
        .thread_for_member(owner_id, conversation, root, None, 50)
        .await
        .unwrap();
    assert_eq!(page.root.thread_reply_count, 1);
    assert!(page.root.thread_last_reply_at.is_some());
    assert_eq!(page.replies.messages.len(), 1);
    let inbox = call(
        &api,
        Method::GET,
        "/api/v1/notifications?limit=50",
        None,
        Some(&owner),
    )
    .await;
    assert!(
        inbox.json["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "thread_reply")
    );
    let sender_inbox = call(
        &api,
        Method::GET,
        "/api/v1/notifications?limit=50",
        None,
        Some(&member),
    )
    .await;
    assert!(
        !sender_inbox.json["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["kind"] == "thread_reply")
    );
    assert_eq!(
        service
            .list(owner_id, conversation, None, None, 50)
            .await
            .unwrap()
            .messages
            .len(),
        1
    );
    assert_eq!(
        service
            .mark_thread_read(owner_id, conversation, root, reply.sequence)
            .await
            .unwrap(),
        reply.sequence
    );
    let inbox = call(
        &api,
        Method::GET,
        "/api/v1/notifications?limit=50",
        None,
        Some(&owner),
    )
    .await;
    assert!(
        inbox.json["notifications"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "thread_reply")
            .all(|item| !item["read_at"].is_null())
    );
    service
        .delete(member_id, conversation, reply.id)
        .await
        .unwrap();
    assert_eq!(
        service
            .thread_for_member(owner_id, conversation, root, None, 50)
            .await
            .unwrap()
            .root
            .thread_reply_count,
        0
    );
}
