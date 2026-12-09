//! Authorization and policy for conversation attachments.

use std::sync::Arc;

use rustchat_domain::{
    attachment::{
        Attachment, is_previewable_image, requested_media_type, safe_file_name, sniff_media_type,
    },
    identity::{AttachmentId, ConversationId, UserId},
};

use crate::{
    error::AppError,
    ports::{AttachmentRepository, AttachmentScanner, AttachmentStorage, DraftSlot, ScanVerdict},
};

enum Verified {
    Accepted(&'static str),
    ContentMismatch,
    Infected,
}

const URL_TTL: std::time::Duration = std::time::Duration::from_secs(5 * 60);
const UPLOAD_TTL: time::Duration = time::Duration::minutes(30);
/// How long a finished upload is kept while its message is still unsent.
const UNSENT_TTL: time::Duration = time::Duration::hours(24);

#[derive(Debug, Clone, Copy)]
pub struct AttachmentConfig {
    pub max_file_bytes: i64,
    pub quota_bytes: i64,
}

pub struct UploadReservation {
    pub attachment_id: AttachmentId,
    pub upload_url: String,
    pub expires_at: time::OffsetDateTime,
    pub required_content_type: &'static str,
}

pub struct AttachmentDownload {
    pub attachment: Attachment,
    pub download_url: String,
    pub expires_at: time::OffsetDateTime,
}

pub struct AttachmentService {
    repository: Arc<dyn AttachmentRepository>,
    storage: Arc<dyn AttachmentStorage>,
    config: AttachmentConfig,
    scanner: Option<Arc<dyn AttachmentScanner>>,
}

impl AttachmentService {
    pub fn quota_bytes(&self) -> i64 {
        self.config.quota_bytes
    }
    pub fn new(
        repository: Arc<dyn AttachmentRepository>,
        storage: Arc<dyn AttachmentStorage>,
        config: AttachmentConfig,
    ) -> Self {
        Self {
            repository,
            storage,
            config,
            scanner: None,
        }
    }

    /// Require every completed upload to pass `scanner`. Without one, files are
    /// accepted after type and size checks only.
    #[must_use]
    pub fn with_scanner(mut self, scanner: Arc<dyn AttachmentScanner>) -> Self {
        self.scanner = Some(scanner);
        self
    }

    pub async fn reserve(
        &self,
        caller: UserId,
        conversation: ConversationId,
        file_name: &str,
        declared_type: &str,
        byte_size: i64,
        draft: Option<DraftSlot>,
    ) -> Result<UploadReservation, AppError> {
        if !(1..=self.config.max_file_bytes).contains(&byte_size) {
            return Err(AppError::AttachmentLimitExceeded);
        }
        let file_name = safe_file_name(file_name)?;
        let media_type = requested_media_type(declared_type)?;
        let id = AttachmentId::new();
        let now = time::OffsetDateTime::now_utc();
        let expires_at = now + UPLOAD_TTL;
        let storage_key = format!("attachments/{}/{}", conversation.as_uuid(), id.as_uuid());
        let (upload_key, _storage_key) = self
            .repository
            .reserve(
                caller,
                conversation,
                id,
                &storage_key,
                &file_name,
                media_type,
                byte_size,
                now,
                expires_at,
                self.config.quota_bytes,
                draft,
            )
            .await?;
        let upload_url = self
            .storage
            .presign_upload(&upload_key, media_type, URL_TTL)
            .await?;
        Ok(UploadReservation {
            attachment_id: id,
            upload_url,
            expires_at: now + time::Duration::seconds(URL_TTL.as_secs() as i64),
            required_content_type: media_type,
        })
    }

    pub async fn complete(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<Attachment, AppError> {
        let (upload_key, storage_key, expected_size) =
            self.repository.pending_upload(caller, attachment).await?;
        let (actual_size, prefix) = self.storage.inspect_upload(&upload_key).await?;
        if !(1..=self.config.max_file_bytes).contains(&actual_size) {
            return Err(AppError::AttachmentLimitExceeded);
        }
        if actual_size != expected_size {
            return Err(AppError::InvalidAttachmentRequest);
        }
        let invalid_content = || {
            AppError::InvalidAttachmentContent(
                rustchat_domain::attachment::AttachmentError::InvalidContent,
            )
        };
        let early_type = sniff_media_type(&prefix).ok_or_else(invalid_content)?;
        // The presigned upload URL stays valid after this check, so the staged
        // object could still be overwritten. Copy it first, then verify and scan
        // only the copy, which clients cannot write to.
        self.storage
            .promote_upload(&upload_key, &storage_key)
            .await?;
        let actual_type = match self.verify_promoted(&storage_key, expected_size).await {
            Ok(Verified::Accepted(actual_type)) if actual_type == early_type => actual_type,
            Ok(Verified::Accepted(_)) | Ok(Verified::ContentMismatch) => {
                let _ = self.storage.delete(&storage_key).await;
                return Err(invalid_content());
            }
            Ok(Verified::Infected) => {
                tracing::warn!(
                    attachment_id = %attachment.as_uuid(),
                    "attachment rejected by malware scanner; removing it"
                );
                self.discard_rejected(caller, attachment, &upload_key, &storage_key)
                    .await;
                return Err(AppError::AttachmentRejected);
            }
            Err(error) => {
                // Fail closed: keep the staged upload so completion can be retried
                // until the reservation expires, but never expose the promoted copy.
                let _ = self.storage.delete(&storage_key).await;
                return Err(error);
            }
        };
        let now = time::OffsetDateTime::now_utc();
        let completed = match self
            .repository
            .complete(
                caller,
                attachment,
                actual_type,
                actual_size,
                now,
                now + UNSENT_TTL,
            )
            .await
        {
            Ok(record) => record,
            Err(error) => {
                let _ = self.storage.delete(&storage_key).await;
                return Err(error);
            }
        };
        let _ = self.storage.delete(&upload_key).await;
        Ok(completed)
    }

    /// Re-inspect the promoted copy and, when a scanner is configured, scan it.
    async fn verify_promoted(
        &self,
        storage_key: &str,
        expected_size: i64,
    ) -> Result<Verified, AppError> {
        let (size, prefix) = self.storage.inspect_upload(storage_key).await?;
        if size != expected_size {
            return Ok(Verified::ContentMismatch);
        }
        let Some(actual_type) = sniff_media_type(&prefix) else {
            return Ok(Verified::ContentMismatch);
        };
        if let Some(scanner) = &self.scanner {
            let object = self.storage.open_object(storage_key).await?;
            match scanner.scan(object).await {
                Ok(ScanVerdict::Clean) => {}
                Ok(ScanVerdict::Infected) => return Ok(Verified::Infected),
                Err(error) => {
                    tracing::warn!(%error, "attachment scan failed; completion refused");
                    return Err(AppError::AttachmentScanUnavailable);
                }
            }
        }
        Ok(Verified::Accepted(actual_type))
    }

    async fn discard_rejected(
        &self,
        caller: UserId,
        attachment: AttachmentId,
        upload_key: &str,
        storage_key: &str,
    ) {
        // Delete the objects first; if that fails the reservation row stays and the
        // expiry cleanup retries the object deletes.
        let objects_gone = self.storage.delete(storage_key).await.is_ok()
            & self.storage.delete(upload_key).await.is_ok();
        if objects_gone {
            let _ = self.repository.delete_unattached(caller, attachment).await;
        }
    }

    /// Inline preview URL for an image whose type was verified on completion.
    /// Authorization is identical to downloads.
    pub async fn preview(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<AttachmentDownload, AppError> {
        let (record, storage_key) = self.repository.for_download(caller, attachment).await?;
        if !is_previewable_image(&record.media_type) {
            return Err(AppError::InvalidAttachmentContent(
                rustchat_domain::attachment::AttachmentError::UnsupportedType,
            ));
        }
        let download_url = self
            .storage
            .presign_preview(&storage_key, &record.media_type, URL_TTL)
            .await?;
        Ok(AttachmentDownload {
            attachment: record,
            download_url,
            expires_at: time::OffsetDateTime::now_utc()
                + time::Duration::seconds(URL_TTL.as_secs() as i64),
        })
    }

    pub async fn attach_to_message(
        &self,
        caller: UserId,
        conversation: ConversationId,
        message: rustchat_domain::identity::MessageId,
        attachments: &[AttachmentId],
    ) -> Result<(), AppError> {
        if attachments.is_empty() || attachments.len() > 10 {
            return Err(AppError::InvalidAttachmentRequest);
        }
        self.repository
            .attach_to_message(caller, conversation, message, attachments)
            .await
    }

    pub async fn list_for_messages(
        &self,
        caller: UserId,
        conversation: ConversationId,
        messages: &[rustchat_domain::identity::MessageId],
    ) -> Result<Vec<Attachment>, AppError> {
        self.repository
            .list_for_messages(caller, conversation, messages)
            .await
    }

    pub async fn draft_attachments(
        &self,
        caller: UserId,
        conversation: ConversationId,
        slot: DraftSlot,
    ) -> Result<Vec<Attachment>, AppError> {
        self.repository
            .draft_attachments(caller, conversation, slot, time::OffsetDateTime::now_utc())
            .await
    }

    pub async fn delete_unattached(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<(), AppError> {
        let (upload_key, storage_key) = self
            .repository
            .delete_unattached(caller, attachment)
            .await?;
        self.storage.delete(&upload_key).await?;
        self.storage.delete(&storage_key).await?;
        Ok(())
    }

    pub async fn download(
        &self,
        caller: UserId,
        attachment: AttachmentId,
    ) -> Result<AttachmentDownload, AppError> {
        let (record, storage_key) = self.repository.for_download(caller, attachment).await?;
        let download_url = self
            .storage
            .presign_download(&storage_key, &record.file_name, URL_TTL)
            .await?;
        Ok(AttachmentDownload {
            attachment: record,
            download_url,
            expires_at: time::OffsetDateTime::now_utc()
                + time::Duration::seconds(URL_TTL.as_secs() as i64),
        })
    }

    /// Remove unsent files that expired, or whose owner lost access to the
    /// conversation: objects first, then their database rows.
    /// Failed object deletes leave the row available for the next scheduled pass.
    pub async fn cleanup_expired_uploads(&self) -> Result<u64, AppError> {
        const BATCH_SIZE: usize = 100;
        let now = time::OffsetDateTime::now_utc();
        let expired = self
            .repository
            .claim_expired_pending_uploads(now, BATCH_SIZE)
            .await?;
        let mut removed = Vec::with_capacity(expired.len());
        let mut retry = Vec::new();
        for item in expired {
            let upload_deleted = self.storage.delete(&item.upload_key).await;
            let final_deleted = self.storage.delete(&item.storage_key).await;
            match (upload_deleted, final_deleted) {
                (Ok(()), Ok(())) => removed.push(item.id),
                (upload, final_object) => {
                    retry.push(item.id);
                    tracing::warn!(
                        attachment_id = %item.id.as_uuid(),
                        upload_delete_failed = upload.is_err(),
                        final_delete_failed = final_object.is_err(),
                        "could not clean an expired attachment upload; it will be retried"
                    );
                }
            }
        }
        self.repository
            .release_expired_pending_uploads(&retry)
            .await?;
        self.repository
            .purge_expired_pending_uploads(&removed, now)
            .await
    }
}

#[cfg(test)]
mod tests;
