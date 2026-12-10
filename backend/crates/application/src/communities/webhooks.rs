//! Incoming webhooks.

use rustchat_domain::{
    identity::{ChannelId, CommunityId, UserId, WebhookId},
    message::{Message, MessageContent},
};

use crate::{error::AppError, ports::Webhook};

use super::{CommunityService, CreatedWebhook, WEBHOOK_NAME_MAX_CHARS};

impl CommunityService {
    /// Creates an incoming webhook for a text channel. The returned secret is
    /// not stored (only its digest is) and cannot be shown again.
    pub async fn create_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        name: String,
    ) -> Result<CreatedWebhook, AppError> {
        let name = name.trim().to_owned();
        if name.is_empty()
            || name.chars().count() > WEBHOOK_NAME_MAX_CHARS
            || name.chars().any(char::is_control)
        {
            return Err(AppError::InvalidConversationRequest);
        }
        let token = self.tokens.generate();
        let webhook = self
            .repo
            .create_webhook(
                caller,
                community,
                channel,
                name,
                token.digest,
                self.clock.now(),
            )
            .await?;
        Ok(CreatedWebhook {
            webhook,
            token: token.raw,
        })
    }

    pub async fn list_webhooks(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<Vec<Webhook>, AppError> {
        self.repo.list_webhooks(caller, community, channel).await
    }

    pub async fn delete_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
    ) -> Result<(), AppError> {
        self.repo
            .delete_webhook(caller, community, channel, webhook)
            .await
    }

    pub async fn rotate_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
    ) -> Result<CreatedWebhook, AppError> {
        let token = self.tokens.generate();
        let webhook = self
            .repo
            .rotate_webhook(
                caller,
                community,
                channel,
                webhook,
                token.digest,
                self.clock.now(),
            )
            .await?;
        Ok(CreatedWebhook {
            webhook,
            token: token.raw,
        })
    }

    /// Whether `secret` belongs to this webhook, without posting anything.
    pub async fn verify_webhook(&self, webhook: WebhookId, secret: &str) -> Result<bool, AppError> {
        self.repo
            .verify_webhook(webhook, self.tokens.digest(secret))
            .await
    }

    /// Posts a message as a webhook. Whether the webhook exists, the secret is
    /// wrong or the channel is gone, the caller only learns `NotFound`.
    pub async fn post_webhook_message(
        &self,
        webhook: WebhookId,
        secret: &str,
        content: String,
        allowed_mentions: Vec<UserId>,
    ) -> Result<Message, AppError> {
        if allowed_mentions.len() > 20
            || allowed_mentions
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != allowed_mentions.len()
        {
            return Err(AppError::InvalidConversationRequest);
        }
        let content = MessageContent::parse(content)?;
        self.repo
            .post_webhook_message(
                webhook,
                self.tokens.digest(secret),
                content,
                allowed_mentions,
                self.clock.now(),
            )
            .await
    }
}
