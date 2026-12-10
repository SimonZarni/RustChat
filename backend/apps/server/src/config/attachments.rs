//! Attachment size limits and malware scanning.

use super::*;

/// Largest single upload, in bytes.
pub(super) fn max_file_bytes(lookup: Lookup<'_>) -> Result<i64, ConfigError> {
    let attachment_max_mib = lookup("RUSTCHAT_ATTACHMENT_MAX_MIB")
        .map(|raw| {
            raw.parse::<u64>()
                .ok()
                .filter(|n| (1..=MAX_ATTACHMENT_MAX_MIB).contains(n))
                .ok_or(ConfigError::InvalidAttachmentMax)
        })
        .transpose()?
        .unwrap_or(DEFAULT_ATTACHMENT_MAX_MIB);
    i64::try_from(attachment_max_mib * 1024 * 1024).map_err(|_| ConfigError::InvalidAttachmentMax)
}

/// Storage allowed per account, in bytes.
pub(super) fn quota_bytes(lookup: Lookup<'_>) -> Result<i64, ConfigError> {
    let attachment_quota_gib = lookup("RUSTCHAT_ATTACHMENT_QUOTA_GIB")
        .map(|raw| {
            raw.parse::<u64>()
                .ok()
                .filter(|n| (1..=100_000).contains(n))
                .ok_or(ConfigError::InvalidAttachmentQuota)
        })
        .transpose()?
        .unwrap_or(DEFAULT_ATTACHMENT_QUOTA_GIB);
    i64::try_from(attachment_quota_gib * 1024 * 1024 * 1024)
        .map_err(|_| ConfigError::InvalidAttachmentQuota)
}

/// Scanning needs object storage, since it streams the stored upload.
pub(super) fn malware_scanner(
    lookup: Lookup<'_>,
    has_storage: bool,
) -> Result<Option<MalwareScannerConfig>, ConfigError> {
    Ok(
        match lookup("RUSTCHAT_CLAMAV_ADDR").filter(|v| !v.trim().is_empty()) {
            None => None,
            Some(address) => {
                let address = address.trim().to_owned();
                let valid_address = address.rsplit_once(':').is_some_and(|(host, port)| {
                    !host.is_empty()
                        && !host.contains(['/', '?', '#', '@', ' '])
                        && port.parse::<u16>().is_ok_and(|port| port != 0)
                });
                let timeout_secs = lookup("RUSTCHAT_CLAMAV_TIMEOUT_SECS")
                    .map(|raw| {
                        raw.parse::<u64>()
                            .ok()
                            .filter(|n| (1..=600).contains(n))
                            .ok_or(ConfigError::InvalidMalwareScanner)
                    })
                    .transpose()?
                    .unwrap_or(60);
                if !valid_address || !has_storage {
                    return Err(ConfigError::InvalidMalwareScanner);
                }
                Some(MalwareScannerConfig {
                    address,
                    timeout: std::time::Duration::from_secs(timeout_secs),
                })
            }
        },
    )
}
