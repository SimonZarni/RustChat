//! Optional external services: each is fully configured or absent.

use super::*;

/// Account email over SMTP.
pub(super) fn email(lookup: Lookup<'_>) -> Result<Option<EmailConfig>, ConfigError> {
    let smtp_host = lookup("RUSTCHAT_SMTP_HOST").filter(|value| !value.trim().is_empty());
    let email_from = lookup("RUSTCHAT_EMAIL_FROM").filter(|value| !value.trim().is_empty());
    let public_url = lookup("RUSTCHAT_PUBLIC_URL").filter(|value| !value.trim().is_empty());
    Ok(
        if smtp_host.is_none() && email_from.is_none() && public_url.is_none() {
            None
        } else {
            let host = smtp_host.ok_or(ConfigError::IncompleteEmailConfig)?;
            let from = email_from.ok_or(ConfigError::IncompleteEmailConfig)?;
            let public_url = public_url.ok_or(ConfigError::IncompleteEmailConfig)?;
            let port = lookup("RUSTCHAT_SMTP_PORT")
                .unwrap_or_else(|| "465".to_owned())
                .parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or(ConfigError::InvalidSmtpPort)?;
            let username = lookup("RUSTCHAT_SMTP_USERNAME").filter(|value| !value.is_empty());
            let password = lookup("RUSTCHAT_SMTP_PASSWORD").filter(|value| !value.is_empty());
            if username.is_some() != password.is_some() {
                return Err(ConfigError::IncompleteSmtpCredentials);
            }
            Some(EmailConfig {
                host,
                port,
                username,
                password,
                from,
                public_url,
            })
        },
    )
}

/// S3-compatible storage for attachments.
pub(super) fn object_storage(
    lookup: Lookup<'_>,
    cookie_secure: bool,
) -> Result<Option<ObjectStorageConfig>, ConfigError> {
    let s3_endpoint = lookup("RUSTCHAT_S3_ENDPOINT").filter(|value| !value.trim().is_empty());
    let s3_bucket = lookup("RUSTCHAT_S3_BUCKET").filter(|value| !value.trim().is_empty());
    let s3_access_key = lookup("RUSTCHAT_S3_ACCESS_KEY_ID").filter(|value| !value.is_empty());
    let s3_secret_key = lookup("RUSTCHAT_S3_SECRET_ACCESS_KEY").filter(|value| !value.is_empty());
    let s3_region = lookup("RUSTCHAT_S3_REGION").filter(|value| !value.trim().is_empty());
    let configured = [
        s3_endpoint.is_some(),
        s3_bucket.is_some(),
        s3_access_key.is_some(),
        s3_secret_key.is_some(),
        s3_region.is_some(),
    ];
    Ok(if configured.iter().all(|value| !value) {
        None
    } else if configured.iter().any(|value| !value) {
        return Err(ConfigError::IncompleteObjectStorageConfig);
    } else {
        let endpoint = s3_endpoint.unwrap();
        let valid_scheme = endpoint.starts_with("https://") || endpoint.starts_with("http://");
        let authority = endpoint
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or_default();
        if !valid_scheme
            || authority.is_empty()
            || authority.contains(['/', '?', '#', '@', ' '])
            || (cookie_secure && endpoint.starts_with("http://"))
        {
            return Err(ConfigError::InvalidObjectStorageEndpoint);
        }
        Some(ObjectStorageConfig {
            endpoint,
            region: s3_region.unwrap(),
            bucket: s3_bucket.unwrap(),
            access_key: s3_access_key.unwrap(),
            secret_key: s3_secret_key.unwrap(),
        })
    })
}

/// Background notifications.
pub(super) fn web_push(lookup: Lookup<'_>) -> Result<Option<WebPushConfig>, ConfigError> {
    let vapid_public =
        lookup("RUSTCHAT_WEB_PUSH_VAPID_PUBLIC_KEY").filter(|v| !v.trim().is_empty());
    let vapid_private =
        lookup("RUSTCHAT_WEB_PUSH_VAPID_PRIVATE_KEY_PEM").filter(|v| !v.trim().is_empty());
    let vapid_subject = lookup("RUSTCHAT_WEB_PUSH_SUBJECT").filter(|v| !v.trim().is_empty());
    let push_configured = [
        vapid_public.is_some(),
        vapid_private.is_some(),
        vapid_subject.is_some(),
    ];
    Ok(if push_configured.iter().all(|v| !v) {
        None
    } else if push_configured.iter().any(|v| !v) {
        return Err(ConfigError::IncompleteWebPushConfig);
    } else {
        let public_key = vapid_public.unwrap();
        let private_key_pem = vapid_private.unwrap().replace("\\n", "\n");
        let subject = vapid_subject.unwrap();
        if public_key.len() < 80
            || public_key.len() > 100
            || !public_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !(private_key_pem.contains("-----BEGIN PRIVATE KEY-----")
                || private_key_pem.contains("-----BEGIN EC PRIVATE KEY-----"))
            || !(subject.starts_with("mailto:") || subject.starts_with("https://"))
        {
            return Err(ConfigError::InvalidWebPushConfig);
        }
        Some(WebPushConfig {
            public_key,
            private_key_pem,
            subject,
        })
    })
}

/// Camera and screen sharing in voice rooms; off unless asked for.
pub(super) fn video_enabled(lookup: Lookup<'_>) -> Result<bool, ConfigError> {
    match lookup("RUSTCHAT_VIDEO_ENABLED").as_deref().map(str::trim) {
        None | Some("" | "false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(ConfigError::InvalidVideoEnabled),
    }
}

const DEFAULT_VIDEO_LIMIT: u32 = 8;
const MAX_VIDEO_LIMIT: u32 = 50;

/// Camera and screen streams a voice room takes at once.
pub(super) fn video_limit(lookup: Lookup<'_>) -> Result<u32, ConfigError> {
    let Some(raw) = lookup("RUSTCHAT_VIDEO_MAX_STREAMS").filter(|v| !v.trim().is_empty()) else {
        return Ok(DEFAULT_VIDEO_LIMIT);
    };
    raw.trim()
        .parse()
        .ok()
        .filter(|limit| (1..=MAX_VIDEO_LIMIT).contains(limit))
        .ok_or(ConfigError::InvalidVideoLimit)
}

/// The server API address: the one given, else the public URL over HTTP.
fn livekit_api_url(lookup: Lookup<'_>, url: &str) -> Result<String, ConfigError> {
    let Some(given) = lookup("RUSTCHAT_LIVEKIT_API_URL").filter(|v| !v.trim().is_empty()) else {
        // `ws` becomes `http` and `wss` becomes `https`.
        return Ok(url.replacen("ws", "http", 1));
    };
    let given = given.trim().trim_end_matches('/');
    let authority = given
        .strip_prefix("https://")
        .or_else(|| given.strip_prefix("http://"))
        .unwrap_or_default();
    if authority.is_empty() || authority.contains(['/', '?', '#', '@', ' ']) {
        return Err(ConfigError::InvalidLiveKitApiUrl);
    }
    Ok(given.to_owned())
}

/// Voice calls.
pub(super) fn livekit(
    lookup: Lookup<'_>,
    cookie_secure: bool,
) -> Result<Option<LiveKitConfig>, ConfigError> {
    let livekit_url = lookup("RUSTCHAT_LIVEKIT_URL").filter(|v| !v.trim().is_empty());
    let livekit_key = lookup("RUSTCHAT_LIVEKIT_API_KEY").filter(|v| !v.trim().is_empty());
    let livekit_secret = lookup("RUSTCHAT_LIVEKIT_API_SECRET").filter(|v| !v.trim().is_empty());
    let livekit_set = [
        livekit_url.is_some(),
        livekit_key.is_some(),
        livekit_secret.is_some(),
    ];
    Ok(if livekit_set.iter().all(|set| !set) {
        None
    } else if livekit_set.iter().any(|set| !set) {
        return Err(ConfigError::IncompleteLiveKitConfig);
    } else {
        let url = livekit_url.unwrap();
        let authority = url
            .strip_prefix("wss://")
            .or_else(|| url.strip_prefix("ws://"))
            .unwrap_or_default();
        if authority.is_empty()
            || authority.contains(['/', '?', '#', '@', ' '])
            || (cookie_secure && url.starts_with("ws://"))
            || livekit_key
                .as_ref()
                .is_some_and(|key| key.contains([' ', '\n', '\r']))
            || livekit_secret
                .as_ref()
                .is_some_and(|secret| secret.len() < 16)
        {
            return Err(ConfigError::InvalidLiveKitUrl);
        }
        let api_url = livekit_api_url(lookup, &url)?;
        Some(LiveKitConfig {
            url,
            api_url,
            api_key: livekit_key.unwrap(),
            api_secret: livekit_secret.unwrap(),
        })
    })
}
