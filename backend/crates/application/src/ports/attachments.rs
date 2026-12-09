//! Attachment metadata, byte storage and scanning.

use async_trait::async_trait;
use rustchat_domain::{
    attachment::Attachment,
    identity::{AttachmentId, ConversationId, MessageId, UserId},
};
use time::OffsetDateTime;

use crate::error::AppError;

/// Where an unsent message is being written: a conversation, or one of its threads.
#[derive(Debug, Clone, Copy)]
pub struct DraftSlot {
    pub thread_root: Option<MessageId>,
}

#[async_trait]
pub trait AttachmentRepository: Send + Sync {
    #[allow(clippy::too_many_arguments)] // One atomic reservation: authorization, quota and insert.
    async fn reserve(
        &self,
        caller: UserId,
        conversation: ConversationId,
        id: AttachmentId,
        storage_key: &str,
        file_name: &str,
        declared_type: &str,
        byte_size: i64,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
        quota_bytes: i64,
        draft: Option<DraftSlot>,
    ) -> Result<(String, String), AppError>;
    /// The caller's own finished, unsent files for one composer, oldest first.
    async fn draft_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        slot: DraftSlot,
        now: OffsetDateTime,
    ) -> Result<Vec<Attachment>, AppError>;
    async fn complete(
        &self,
        caller: UserId,
        attachment: AttachmentId,
        media_type: &str,
        actual_size: i64,
        now: OffsetDateTime,
        keep_until: OffsetDateTime,
    ) -> Result<Attachment, AppError>;
    async fn pending_upload(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String, i64), AppError>;
    async fn for_download(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(Attachment, String), AppError>;
    async fn attach_to_message(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: MessageId,
        attachments: &[AttachmentId],
    ) -> Result<(), AppError>;
    async fn list_for_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[MessageId],
    ) -> Result<Vec<Attachment>, AppError>;
    async fn delete_unattached(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(String, String), AppError>;
    async fn claim_expired_pending_uploads(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<ExpiredAttachmentUpload>, AppError>;
    async fn release_expired_pending_uploads(&self, ids: &[AttachmentId]) -> Result<(), AppError>;
    async fn purge_expired_pending_uploads(
        &self,
        ids: &[AttachmentId],
        now: OffsetDateTime,
    ) -> Result<u64, AppError>;
}

#[derive(Debug, Clone)]
pub struct ExpiredAttachmentUpload {
    pub id: AttachmentId,
    pub upload_key: String,
    pub storage_key: String,
}

#[async_trait]
pub trait AttachmentStorage: Send + Sync {
    async fn presign_upload(
        &self,
        storage_key: &str,
        content_type: &str,
        expires_in: std::time::Duration,
    ) -> Result<String, AppError>;
    async fn inspect_upload(&self, storage_key: &str) -> Result<(i64, Vec<u8>), AppError>;
    async fn promote_upload(&self, upload_key: &str, storage_key: &str) -> Result<(), AppError>;
    async fn presign_download(
        &self,
        storage_key: &str,
        file_name: &str,
        expires_in: std::time::Duration,
    ) -> Result<String, AppError>;
    /// Short-lived inline URL for an already verified image. The response type
    /// is the caller-supplied, sniffed raster image type.
    async fn presign_preview(
        &self,
        storage_key: &str,
        media_type: &str,
        expires_in: std::time::Duration,
    ) -> Result<String, AppError>;
    /// Stream an object's bytes without loading it into memory.
    async fn open_object(&self, storage_key: &str) -> Result<AttachmentReader, AppError>;
    async fn delete(&self, storage_key: &str) -> Result<(), AppError>;
}

pub type AttachmentReader = Box<dyn tokio::io::AsyncRead + Send + Unpin>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanVerdict {
    Clean,
    Infected,
}

/// Malware scanner for uploaded bytes. An `Err` means the scan could not be
/// completed; callers must treat that as "not safe", never as clean.
#[async_trait]
pub trait AttachmentScanner: Send + Sync {
    async fn scan(&self, object: AttachmentReader) -> Result<ScanVerdict, AppError>;
}
