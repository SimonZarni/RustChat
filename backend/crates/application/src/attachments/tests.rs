use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use rustchat_domain::identity::MessageId;
use time::OffsetDateTime;

use super::*;
use crate::ports::{AttachmentReader, ExpiredAttachmentUpload};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nbody";

fn record(media_type: &str) -> Attachment {
    Attachment {
        id: AttachmentId::new(),
        conversation_id: ConversationId::new(),
        owner_id: UserId::new(),
        message_id: None,
        file_name: "a".into(),
        media_type: media_type.into(),
        byte_size: PNG.len() as i64,
        created_at: OffsetDateTime::now_utc(),
    }
}

#[derive(Default)]
struct Repo {
    media_type: Mutex<String>,
    completed: AtomicBool,
    deleted: AtomicBool,
}

#[async_trait]
impl AttachmentRepository for Repo {
    async fn reserve(
        &self,
        _: UserId,
        _: ConversationId,
        _: AttachmentId,
        _: &str,
        _: &str,
        _: &str,
        _: i64,
        _: OffsetDateTime,
        _: OffsetDateTime,
        _: i64,
        _: Option<DraftSlot>,
    ) -> Result<(String, String), AppError> {
        unreachable!()
    }
    async fn draft_attachments(
        &self,
        _: UserId,
        _: ConversationId,
        _: DraftSlot,
        _: OffsetDateTime,
    ) -> Result<Vec<Attachment>, AppError> {
        unreachable!()
    }
    async fn complete(
        &self,
        _: UserId,
        _: AttachmentId,
        media_type: &str,
        _: i64,
        _: OffsetDateTime,
        _: OffsetDateTime,
    ) -> Result<Attachment, AppError> {
        self.completed.store(true, Ordering::SeqCst);
        Ok(record(media_type))
    }
    async fn pending_upload(
        &self,
        _: UserId,
        _: AttachmentId,
    ) -> Result<(String, String, i64), AppError> {
        Ok(("staging/k".into(), "final/k".into(), PNG.len() as i64))
    }
    async fn for_download(
        &self,
        _: UserId,
        _: AttachmentId,
    ) -> Result<(Attachment, String), AppError> {
        Ok((record(&self.media_type.lock().unwrap()), "final/k".into()))
    }
    async fn attach_to_message(
        &self,
        _: UserId,
        _: ConversationId,
        _: MessageId,
        _: &[AttachmentId],
    ) -> Result<(), AppError> {
        unreachable!()
    }
    async fn list_for_messages(
        &self,
        _: UserId,
        _: ConversationId,
        _: &[MessageId],
    ) -> Result<Vec<Attachment>, AppError> {
        unreachable!()
    }
    async fn delete_unattached(
        &self,
        _: UserId,
        _: AttachmentId,
    ) -> Result<(String, String), AppError> {
        self.deleted.store(true, Ordering::SeqCst);
        Ok(("staging/k".into(), "final/k".into()))
    }
    async fn claim_expired_pending_uploads(
        &self,
        _: OffsetDateTime,
        _: usize,
    ) -> Result<Vec<ExpiredAttachmentUpload>, AppError> {
        unreachable!()
    }
    async fn release_expired_pending_uploads(&self, _: &[AttachmentId]) -> Result<(), AppError> {
        unreachable!()
    }
    async fn purge_expired_pending_uploads(
        &self,
        _: &[AttachmentId],
        _: OffsetDateTime,
    ) -> Result<u64, AppError> {
        unreachable!()
    }
}

#[derive(Default)]
struct Store {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    preview_requests: Mutex<Vec<String>>,
}

impl Store {
    fn with(staged: &[u8]) -> Self {
        let store = Self::default();
        store
            .objects
            .lock()
            .unwrap()
            .insert("staging/k".into(), staged.to_vec());
        store
    }
    fn has(&self, key: &str) -> bool {
        self.objects.lock().unwrap().contains_key(key)
    }
}

#[async_trait]
impl AttachmentStorage for Store {
    async fn presign_upload(
        &self,
        _: &str,
        _: &str,
        _: std::time::Duration,
    ) -> Result<String, AppError> {
        unreachable!()
    }
    async fn inspect_upload(&self, key: &str) -> Result<(i64, Vec<u8>), AppError> {
        let objects = self.objects.lock().unwrap();
        let bytes = objects.get(key).ok_or(AppError::NotFound)?;
        Ok((bytes.len() as i64, bytes.clone()))
    }
    async fn promote_upload(&self, from: &str, to: &str) -> Result<(), AppError> {
        let mut objects = self.objects.lock().unwrap();
        let bytes = objects.get(from).cloned().ok_or(AppError::NotFound)?;
        objects.insert(to.into(), bytes);
        Ok(())
    }
    async fn presign_download(
        &self,
        _: &str,
        _: &str,
        _: std::time::Duration,
    ) -> Result<String, AppError> {
        unreachable!()
    }
    async fn presign_preview(
        &self,
        key: &str,
        media_type: &str,
        _: std::time::Duration,
    ) -> Result<String, AppError> {
        self.preview_requests
            .lock()
            .unwrap()
            .push(format!("{key}:{media_type}"));
        Ok("https://objects.test/preview".into())
    }
    async fn open_object(&self, key: &str) -> Result<AttachmentReader, AppError> {
        let bytes = self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(AppError::NotFound)?;
        Ok(Box::new(std::io::Cursor::new(bytes)))
    }
    async fn delete(&self, key: &str) -> Result<(), AppError> {
        self.objects.lock().unwrap().remove(key);
        Ok(())
    }
}

struct Scanner(Result<ScanVerdict, ()>);

#[async_trait]
impl AttachmentScanner for Scanner {
    async fn scan(&self, _: AttachmentReader) -> Result<ScanVerdict, AppError> {
        self.0.map_err(|()| AppError::internal("clamd down"))
    }
}

fn service(
    repo: Arc<Repo>,
    store: Arc<Store>,
    scanner: Option<Result<ScanVerdict, ()>>,
) -> AttachmentService {
    let service = AttachmentService::new(
        repo,
        store,
        AttachmentConfig {
            max_file_bytes: 1024,
            quota_bytes: 4096,
        },
    );
    match scanner {
        Some(result) => service.with_scanner(Arc::new(Scanner(result))),
        None => service,
    }
}

#[tokio::test]
async fn clean_files_are_promoted_and_completed() {
    let (repo, store) = (Arc::new(Repo::default()), Arc::new(Store::with(PNG)));
    let service = service(repo.clone(), store.clone(), Some(Ok(ScanVerdict::Clean)));
    let done = service
        .complete(UserId::new(), AttachmentId::new())
        .await
        .unwrap();
    assert_eq!(done.media_type, "image/png");
    assert!(repo.completed.load(Ordering::SeqCst));
    assert!(store.has("final/k"));
    assert!(!store.has("staging/k"));
}

#[tokio::test]
async fn unscanned_deployments_keep_existing_behaviour() {
    let (repo, store) = (Arc::new(Repo::default()), Arc::new(Store::with(PNG)));
    let service = service(repo, store, None);
    assert!(
        service
            .complete(UserId::new(), AttachmentId::new())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn infected_files_are_rejected_and_every_copy_removed() {
    let (repo, store) = (Arc::new(Repo::default()), Arc::new(Store::with(PNG)));
    let service = service(repo.clone(), store.clone(), Some(Ok(ScanVerdict::Infected)));
    let error = service
        .complete(UserId::new(), AttachmentId::new())
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::AttachmentRejected));
    assert!(!repo.completed.load(Ordering::SeqCst));
    assert!(repo.deleted.load(Ordering::SeqCst));
    assert!(!store.has("final/k"));
    assert!(!store.has("staging/k"));
}

#[tokio::test]
async fn scanner_outage_fails_closed_but_keeps_the_upload_retryable() {
    let (repo, store) = (Arc::new(Repo::default()), Arc::new(Store::with(PNG)));
    let service = service(repo.clone(), store.clone(), Some(Err(())));
    let error = service
        .complete(UserId::new(), AttachmentId::new())
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::AttachmentScanUnavailable));
    assert!(!repo.completed.load(Ordering::SeqCst));
    assert!(!repo.deleted.load(Ordering::SeqCst));
    assert!(
        !store.has("final/k"),
        "unscanned copy must not stay reachable"
    );
    assert!(
        store.has("staging/k"),
        "upload stays so completion can be retried"
    );
}

#[tokio::test]
async fn disallowed_content_never_reaches_the_database() {
    let (repo, store) = (
        Arc::new(Repo::default()),
        Arc::new(Store::with(b"\0\x01binary1234")),
    );
    let service = service(repo.clone(), store.clone(), Some(Ok(ScanVerdict::Clean)));
    assert!(matches!(
        service.complete(UserId::new(), AttachmentId::new()).await,
        Err(AppError::InvalidAttachmentContent(_))
    ));
    assert!(!repo.completed.load(Ordering::SeqCst));
    assert!(!store.has("final/k"));
}

#[tokio::test]
async fn previews_are_only_issued_for_verified_raster_images() {
    for (media_type, allowed) in [
        ("image/png", true),
        ("image/webp", true),
        ("application/pdf", false),
        ("text/plain", false),
        ("image/svg+xml", false),
    ] {
        let repo = Arc::new(Repo::default());
        *repo.media_type.lock().unwrap() = media_type.into();
        let store = Arc::new(Store::default());
        let service = service(repo, store.clone(), None);
        let result = service.preview(UserId::new(), AttachmentId::new()).await;
        assert_eq!(result.is_ok(), allowed, "{media_type}");
        assert_eq!(
            store.preview_requests.lock().unwrap().len(),
            usize::from(allowed)
        );
    }
}
