//! Unsent files that follow their owner between devices: privacy, expiry and cleanup.

mod common;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use axum::{
    Router,
    http::{Method, StatusCode},
};
use common::{Options, app, call, sign_in};
use rustchat_application::{
    attachments::{AttachmentConfig, AttachmentService},
    error::AppError,
    ports::{AttachmentReader, AttachmentStorage},
};
use rustchat_infrastructure::{MIGRATOR, postgres::PgAttachmentRepository};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Default)]
struct MemoryStorage {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    fail_deletes: AtomicBool,
}

#[async_trait]
impl AttachmentStorage for MemoryStorage {
    async fn presign_upload(
        &self,
        key: &str,
        _: &str,
        _: std::time::Duration,
    ) -> Result<String, AppError> {
        // Stands in for the client's direct upload.
        self.objects
            .lock()
            .unwrap()
            .insert(key.into(), PNG.to_vec());
        Ok(format!("memory://{key}"))
    }
    async fn inspect_upload(&self, key: &str) -> Result<(i64, Vec<u8>), AppError> {
        let objects = self.objects.lock().unwrap();
        let bytes = objects.get(key).ok_or(AppError::NotFound)?;
        Ok((bytes.len() as i64, bytes.clone()))
    }
    async fn promote_upload(&self, from: &str, to: &str) -> Result<(), AppError> {
        let mut objects = self.objects.lock().unwrap();
        let bytes = objects.get(from).ok_or(AppError::NotFound)?.clone();
        objects.insert(to.into(), bytes);
        Ok(())
    }
    async fn presign_download(
        &self,
        key: &str,
        _: &str,
        _: std::time::Duration,
    ) -> Result<String, AppError> {
        Ok(format!("memory://{key}"))
    }
    async fn presign_preview(
        &self,
        key: &str,
        _: &str,
        _: std::time::Duration,
    ) -> Result<String, AppError> {
        Ok(format!("memory://{key}"))
    }
    async fn open_object(&self, key: &str) -> Result<AttachmentReader, AppError> {
        let bytes = self.inspect_upload(key).await?.1;
        Ok(Box::new(std::io::Cursor::new(bytes)))
    }
    async fn delete(&self, key: &str) -> Result<(), AppError> {
        if self.fail_deletes.load(Ordering::SeqCst) {
            return Err(AppError::internal("storage is down"));
        }
        self.objects.lock().unwrap().remove(key);
        Ok(())
    }
}

struct Fixture {
    api: Router,
    pool: PgPool,
    service: Arc<AttachmentService>,
    storage: Arc<MemoryStorage>,
    alice: String,
    bobby: String,
    outsider: String,
    conversation: String,
}

async fn fixture(pool: PgPool) -> Fixture {
    let storage = Arc::new(MemoryStorage::default());
    let service = Arc::new(AttachmentService::new(
        Arc::new(PgAttachmentRepository::new(pool.clone())),
        storage.clone(),
        AttachmentConfig {
            max_file_bytes: 1024,
            quota_bytes: 64 * 1024,
        },
    ));
    let api = app(
        pool.clone(),
        Options {
            attachments: Some(service.clone()),
            ..Options::default()
        },
    );
    let alice = sign_in(&api, "draftalice").await;
    let bobby = sign_in(&api, "draftbobby").await;
    let outsider = sign_in(&api, "draftoutsider").await;
    let created = call(
        &api,
        Method::POST,
        "/api/v1/conversations",
        Some(json!({"type":"direct","username":"draftbobby"})),
        Some(&alice),
    )
    .await;
    let conversation = created.json["conversation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    Fixture {
        api,
        pool,
        service,
        storage,
        alice,
        bobby,
        outsider,
        conversation,
    }
}

impl Fixture {
    async fn reserve(&self, draft: bool, root: Option<&str>) -> common::Reply {
        let mut body = json!({"file_name":"a.png","content_type":"image/png","byte_size":PNG.len(),"draft":draft});
        if let Some(root) = root {
            body["thread_root_id"] = json!(root);
        }
        call(
            &self.api,
            Method::POST,
            &format!("/api/v1/conversations/{}/attachments", self.conversation),
            Some(body),
            Some(&self.alice),
        )
        .await
    }

    async fn upload(&self, draft: bool, root: Option<&str>) -> String {
        let reserved = self.reserve(draft, root).await;
        assert_eq!(reserved.status, StatusCode::CREATED, "{:?}", reserved.json);
        let id = reserved.json["attachment_id"].as_str().unwrap().to_owned();
        let completed = call(
            &self.api,
            Method::POST,
            &format!("/api/v1/attachments/{id}/complete"),
            None,
            Some(&self.alice),
        )
        .await;
        assert_eq!(completed.status, StatusCode::OK, "{:?}", completed.json);
        id
    }

    async fn list(&self, cookie: &str, root: Option<&str>) -> common::Reply {
        let query = root.map_or(String::new(), |root| format!("?thread_root_id={root}"));
        call(
            &self.api,
            Method::GET,
            &format!(
                "/api/v1/conversations/{}/draft/attachments{query}",
                self.conversation
            ),
            None,
            Some(cookie),
        )
        .await
    }

    async fn listed(&self, cookie: &str, root: Option<&str>) -> Vec<String> {
        let reply = self.list(cookie, root).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.json);
        reply.json["attachments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn send(&self, attachments: &[&str]) -> common::Reply {
        call(
            &self.api,
            Method::POST,
            &format!("/api/v1/conversations/{}/messages", self.conversation),
            Some(json!({"client_message_id":Uuid::now_v7(),"content":"here","attachment_ids":attachments})),
            Some(&self.alice),
        )
        .await
    }

    async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM message_attachments")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unsent_files_are_private_scoped_to_their_composer_and_limited(pool: PgPool) {
    let f = fixture(pool).await;
    let root = f.send(&[]).await.json["message"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let kept = f.upload(true, None).await;
    let threaded = f.upload(true, Some(&root)).await;
    f.upload(false, None).await; // an older client: never offered back

    assert_eq!(f.listed(&f.alice, None).await, std::slice::from_ref(&kept));
    assert_eq!(f.listed(&f.alice, Some(&root)).await, [threaded]);
    assert!(f.listed(&f.bobby, None).await.is_empty());
    assert_eq!(
        f.list(&f.outsider, None).await.status,
        StatusCode::NOT_FOUND
    );
    let unknown = Uuid::now_v7().to_string();
    assert_eq!(
        f.reserve(true, Some(&unknown)).await.status,
        StatusCode::NOT_FOUND
    );

    let hours: f64 = sqlx::query_scalar("SELECT (extract(epoch FROM expires_at - now())/3600)::float8 FROM message_attachments WHERE id=$1")
        .bind(Uuid::parse_str(&kept).unwrap())
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert!((23.9..=24.0).contains(&hours), "{hours}");

    for _ in 0..9 {
        f.upload(true, None).await;
    }
    let eleventh = f.reserve(true, None).await;
    assert!(eleventh.status.is_client_error(), "{:?}", eleventh.json);

    let sent = f.send(&[&kept]).await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.json);
    assert!(!f.listed(&f.alice, None).await.contains(&kept));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn expired_unsent_files_cannot_be_sent_and_are_removed(pool: PgPool) {
    let f = fixture(pool).await;
    let sent_file = f.upload(true, None).await;
    assert_eq!(f.send(&[&sent_file]).await.status, StatusCode::CREATED);
    let old = f.upload(true, None).await;
    let fresh = f.upload(true, None).await;
    // Age both the sent file and one unsent file; only the unsent one may go.
    for id in [&sent_file, &old] {
        sqlx::query(
            "UPDATE message_attachments SET expires_at=now()-interval '1 second' WHERE id=$1",
        )
        .bind(Uuid::parse_str(id).unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
    }
    assert_eq!(f.listed(&f.alice, None).await, [fresh]);
    assert_eq!(f.send(&[&old]).await.status, StatusCode::NOT_FOUND);
    let objects = f.storage.objects.lock().unwrap().len();
    assert_eq!(f.service.cleanup_expired_uploads().await.unwrap(), 1);
    assert_eq!(f.storage.objects.lock().unwrap().len(), objects - 1);
    assert_eq!(f.rows().await, 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn losing_access_removes_unsent_files_even_if_storage_fails_at_first(pool: PgPool) {
    let f = fixture(pool).await;
    f.upload(true, None).await;
    assert_eq!(f.service.cleanup_expired_uploads().await.unwrap(), 0);

    sqlx::query("DELETE FROM conversation_members WHERE conversation_id=$1 AND user_id=(SELECT id FROM users WHERE username='draftalice')")
        .bind(Uuid::parse_str(&f.conversation).unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(f.list(&f.alice, None).await.status, StatusCode::NOT_FOUND);

    f.storage.fail_deletes.store(true, Ordering::SeqCst);
    assert_eq!(f.service.cleanup_expired_uploads().await.unwrap(), 0);
    assert_eq!(f.rows().await, 1, "kept for retry");
    f.storage.fail_deletes.store(false, Ordering::SeqCst);
    assert_eq!(f.service.cleanup_expired_uploads().await.unwrap(), 1);
    assert_eq!(f.rows().await, 0);
    assert!(f.storage.objects.lock().unwrap().is_empty());
}
