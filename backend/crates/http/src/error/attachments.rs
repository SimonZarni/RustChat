//! File uploads, scanning and storage.

use super::*;

pub(super) fn describe(error: AppError) -> Problem {
    use AppError as E;
    match error {
        E::InvalidAttachmentRequest => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_ATTACHMENT_REQUEST",
            "The attachment request is invalid.",
        ),
        E::AttachmentLimitExceeded => problem(
            StatusCode::PAYLOAD_TOO_LARGE,
            "ATTACHMENT_LIMIT_EXCEEDED",
            "The attachment exceeds the file-size or account-storage limit.",
        ),
        E::InvalidAttachmentContent(error) => problem(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "UNSUPPORTED_ATTACHMENT_TYPE",
            error.to_string(),
        ),
        E::AttachmentRejected => problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "ATTACHMENT_REJECTED",
            "The file was rejected by the safety scan and was not stored.",
        ),
        E::AttachmentScanUnavailable => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "ATTACHMENT_SCAN_UNAVAILABLE",
            "The file could not be scanned right now. Try completing the upload again shortly.",
        ),
        E::AttachmentStorageUnavailable => problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "ATTACHMENT_STORAGE_UNAVAILABLE",
            "Attachment storage is not configured.",
        ),
        other => unmapped(&other),
    }
}
