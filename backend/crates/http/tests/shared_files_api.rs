mod common;

use axum::http::{Method, StatusCode};
use common::{Options, app, call, sign_in};
use rustchat_infrastructure::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrator = "MIGRATOR")]
async fn shared_files_are_paged_filtered_and_private(pool: PgPool) {
    let api = app(pool.clone(), Options::default());
    let alice = sign_in(&api, "filelistalice").await;
    let bob = sign_in(&api, "filelistbob").await;
    let outsider = sign_in(&api, "filelistoutsider").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"filelistbob"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"].as_str().unwrap();
    let messages = format!("/api/v1/conversations/{conversation}/messages");
    let alice_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='filelistalice'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let bob_id: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE username='filelistbob'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let conv_id = Uuid::parse_str(conversation).unwrap();
    let mut message_ids = Vec::new();
    for (cookie, owner, name, kind) in [
        (&alice, alice_id, "one.txt", "text/plain"),
        (&bob, bob_id, "two.pdf", "application/pdf"),
        (&alice, alice_id, "three.png", "image/png"),
    ] {
        let message = call(
            &api,
            Method::POST,
            &messages,
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"file"})),
            Some(cookie),
        )
        .await;
        assert_eq!(message.status, StatusCode::CREATED);
        let id = Uuid::parse_str(message.json["message"]["id"].as_str().unwrap()).unwrap();
        message_ids.push(id);
        let attachment = Uuid::now_v7();
        sqlx::query("INSERT INTO message_attachments(id,conversation_id,owner_id,message_id,position,storage_key,upload_key,file_name,media_type,byte_size,state,created_at,expires_at) VALUES($1,$2,$3,$4,0,$5,$6,$7,$8,100,'ready',now(),now()+interval '1 hour')")
            .bind(attachment).bind(conv_id).bind(owner).bind(id).bind(format!("s/{attachment}")).bind(format!("u/{attachment}")).bind(name).bind(kind).execute(&pool).await.unwrap();
    }
    let path = format!("/api/v1/conversations/{conversation}/files");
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
            &format!("{path}?before_sequence=2"),
            None,
            Some(&alice)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(
            &api,
            Method::GET,
            &format!("{path}?category=unknown"),
            None,
            Some(&alice)
        )
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let first = call(
        &api,
        Method::GET,
        &format!("{path}?limit=1"),
        None,
        Some(&alice),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.json["files"][0]["file_name"], "three.png");
    assert_eq!(first.json["used_bytes"], 200);
    let next = format!(
        "{path}?limit=1&before_sequence={}&before_id={}",
        first.json["next_before_sequence"],
        first.json["next_before_id"].as_str().unwrap()
    );
    let second = call(&api, Method::GET, &next, None, Some(&alice)).await;
    assert_eq!(second.json["files"][0]["file_name"], "two.pdf");
    let pdf = call(
        &api,
        Method::GET,
        &format!("{path}?category=pdf"),
        None,
        Some(&alice),
    )
    .await;
    assert_eq!(pdf.json["files"].as_array().unwrap().len(), 1);
    sqlx::query("INSERT INTO user_blocks(blocker_id,blocked_id) VALUES($1,$2)")
        .bind(alice_id)
        .bind(bob_id)
        .execute(&pool)
        .await
        .unwrap();
    let hidden = call(&api, Method::GET, &path, None, Some(&alice)).await;
    assert_eq!(hidden.json["files"].as_array().unwrap().len(), 2);
    sqlx::query("UPDATE messages SET deleted_at=now() WHERE id=$1")
        .bind(message_ids[2])
        .execute(&pool)
        .await
        .unwrap();
    let remaining = call(&api, Method::GET, &path, None, Some(&alice)).await;
    assert_eq!(remaining.json["files"].as_array().unwrap().len(), 1);
}
