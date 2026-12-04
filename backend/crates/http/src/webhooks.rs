//! Incoming webhooks: a channel manager creates a secret URL, and anything that
//! can send an HTTP POST can then post a message into that channel.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use rustchat_application::{error::AppError, ports::Webhook};
use rustchat_domain::identity::{ChannelId, CommunityId, WebhookId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{ApiJson, AuthUser},
    client_ip::ClientIp,
    error::ApiError,
};

/// The secret is a 256-bit token; anything much longer is not ours.
const MAX_SECRET_LEN: usize = 128;
/// Room for the largest message plus JSON escaping.
pub const MAX_POST_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateWebhook {
    name: String,
}

#[derive(Serialize)]
pub struct WebhookDto {
    id: Uuid,
    channel_id: Uuid,
    name: String,
    created_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    last_used_at: Option<OffsetDateTime>,
}

impl From<Webhook> for WebhookDto {
    fn from(webhook: Webhook) -> Self {
        Self {
            id: webhook.id.as_uuid(),
            channel_id: webhook.channel_id.as_uuid(),
            name: webhook.name,
            created_by: webhook.created_by.map(|user| user.as_uuid()),
            created_at: webhook.created_at,
            last_used_at: webhook.last_used_at,
        }
    }
}

#[derive(Serialize)]
pub struct WebhookListEnvelope {
    webhooks: Vec<WebhookDto>,
}

#[derive(Serialize)]
pub struct CreatedWebhookEnvelope {
    webhook: WebhookDto,
    /// The secret. It is shown once and cannot be retrieved again.
    token: String,
    /// Path to POST to, relative to the site's origin.
    url_path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostWebhookMessage {
    content: String,
    #[serde(default)]
    allowed_mentions: Vec<Uuid>,
}

#[derive(Serialize)]
pub struct PostedMessage {
    message_id: Uuid,
    sequence: i64,
}

fn community_id(raw: &str) -> Result<CommunityId, ApiError> {
    Uuid::parse_str(raw)
        .map(CommunityId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))
}

fn channel_id(raw: &str) -> Result<ChannelId, ApiError> {
    Uuid::parse_str(raw)
        .map(ChannelId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, channel)): Path<(String, String)>,
) -> Result<Json<WebhookListEnvelope>, ApiError> {
    let webhooks = state
        .communities
        .list_webhooks(
            auth.user.id,
            community_id(&community)?,
            channel_id(&channel)?,
        )
        .await?;
    Ok(Json(WebhookListEnvelope {
        webhooks: webhooks.into_iter().map(WebhookDto::from).collect(),
    }))
}

pub async fn create(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, channel)): Path<(String, String)>,
    ApiJson(body): ApiJson<CreateWebhook>,
) -> Result<(StatusCode, Json<CreatedWebhookEnvelope>), ApiError> {
    let created = state
        .communities
        .create_webhook(
            auth.user.id,
            community_id(&community)?,
            channel_id(&channel)?,
            body.name,
        )
        .await?;
    let url_path = format!(
        "/api/v1/webhooks/{}/{}",
        created.webhook.id.as_uuid(),
        created.token
    );
    Ok((
        StatusCode::CREATED,
        Json(CreatedWebhookEnvelope {
            webhook: created.webhook.into(),
            token: created.token,
            url_path,
        }),
    ))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, channel, webhook)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let webhook = Uuid::parse_str(&webhook)
        .map(WebhookId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    state
        .communities
        .delete_webhook(
            auth.user.id,
            community_id(&community)?,
            channel_id(&channel)?,
            webhook,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn rotate(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    Path((community, channel, webhook)): Path<(String, String, String)>,
) -> Result<Json<CreatedWebhookEnvelope>, ApiError> {
    let webhook = Uuid::parse_str(&webhook)
        .map(WebhookId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))?;
    let created = state
        .communities
        .rotate_webhook(
            auth.user.id,
            community_id(&community)?,
            channel_id(&channel)?,
            webhook,
        )
        .await?;
    let url_path = format!(
        "/api/v1/webhooks/{}/{}",
        created.webhook.id.as_uuid(),
        created.token
    );
    Ok(Json(CreatedWebhookEnvelope {
        webhook: created.webhook.into(),
        token: created.token,
        url_path,
    }))
}

/// `POST /api/v1/webhooks/{id}/{secret}`. The secret in the URL is the only
/// credential, so every failure looks the same (`404`) and failures count
/// against the caller's network.
pub async fn post(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path((raw_id, secret)): Path<(String, String)>,
    ApiJson(body): ApiJson<PostWebhookMessage>,
) -> Result<(StatusCode, Json<PostedMessage>), ApiError> {
    let webhook = match Uuid::parse_str(&raw_id) {
        Ok(id) if secret.len() <= MAX_SECRET_LEN => WebhookId::from_uuid(id),
        _ => return Err(refuse(&state, ip).await),
    };
    // Wrong secrets must not use up the real webhook's budget, so the secret is
    // checked before that budget is spent.
    if !state.communities.verify_webhook(webhook, &secret).await? {
        return Err(refuse(&state, ip).await);
    }
    if let Some(limits) = &state.api_limits {
        limits.enforce_webhook(webhook).await?;
    }
    match state
        .communities
        .post_webhook_message(
            webhook,
            &secret,
            body.content,
            body.allowed_mentions
                .into_iter()
                .map(rustchat_domain::identity::UserId::from_uuid)
                .collect(),
        )
        .await
    {
        Ok(message) => {
            for recipient in &message.mentioned_user_ids {
                state.publish_notification(crate::NotificationEvent {
                    event_id: message.id.as_uuid(),
                    recipient_id: recipient.as_uuid(),
                    kind: "mention".to_owned(),
                    occurred_at: message.created_at,
                });
            }
            Ok((
                StatusCode::CREATED,
                Json(PostedMessage {
                    message_id: message.id.as_uuid(),
                    sequence: message.sequence,
                }),
            ))
        }
        Err(AppError::NotFound) => Err(refuse(&state, ip).await),
        Err(other) => Err(other.into()),
    }
}

/// A wrong or unknown webhook: spend the caller's failure budget, then answer
/// `404` (or `429` once that budget is gone).
async fn refuse(state: &AppState, ip: std::net::IpAddr) -> ApiError {
    if let Some(limits) = &state.api_limits
        && let Err(error) = limits.enforce_unauthenticated(ip).await
    {
        return error.into();
    }
    AppError::NotFound.into()
}
