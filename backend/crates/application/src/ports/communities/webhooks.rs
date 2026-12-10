//! Incoming webhooks.

use async_trait::async_trait;
use rustchat_domain::{
    identity::{ChannelId, CommunityId, UserId, WebhookId},
    message::{Message, MessageContent},
};
use time::OffsetDateTime;

use crate::error::AppError;

use crate::ports::TokenDigest;

use super::Webhook;

#[async_trait]
pub trait CommunityWebhooks: Send + Sync {
    /// Creates a webhook for a text channel; the caller needs the manage-channels
    /// permission. Records an audit event.
    async fn create_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        name: String,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError>;
    async fn list_webhooks(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<Vec<Webhook>, AppError>;
    async fn delete_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
    ) -> Result<(), AppError>;
    async fn rotate_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError>;
    /// Whether `token_digest` is the secret of this live webhook. Lets a caller
    /// spend a rate-limit budget only for requests that know the secret.
    async fn verify_webhook(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
    ) -> Result<bool, AppError>;
    /// Posts as the webhook when `token_digest` matches. A wrong secret, an
    /// unknown webhook and a deleted channel all return `NotFound`.
    async fn post_webhook_message(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
        content: MessageContent,
        allowed_mentions: Vec<UserId>,
        now: OffsetDateTime,
    ) -> Result<Message, AppError>;
}
