//! Community membership, text-channel and role workflows.

use std::sync::Arc;

use rustchat_domain::{
    community::{Category, Channel, ChannelType, Community, Role},
    identity::{CategoryId, ChannelId, CommunityId, RoleId, User, UserId, WebhookId},
    message::{Message, MessageContent},
};
use time::Duration;

use crate::{
    error::AppError,
    ports::{Clock, CommunityRepository, TokenService, Webhook},
};

/// Longest webhook name; the name is shown as the author of its messages.
pub const WEBHOOK_NAME_MAX_CHARS: usize = 80;

/// A webhook together with its secret, which is only ever shown at creation.
pub struct CreatedWebhook {
    pub webhook: Webhook,
    pub token: String,
}

pub const VIEW: u64 = 1;
pub const MANAGE_COMMUNITY: u64 = 2;
pub const MANAGE_CHANNELS: u64 = 4;
pub const MANAGE_ROLES: u64 = 8;
pub const MANAGE_MEMBERS: u64 = 16;
pub const CREATE_INVITES: u64 = 32;
pub const SEND_MESSAGES: u64 = 64;
pub const READ_MESSAGES: u64 = 128;
pub const MANAGE_MESSAGES: u64 = 256;
pub const ALL_PERMISSIONS: u64 = 1023;
pub const CONNECT_VOICE: u64 = 512;

#[derive(Clone, Copy)]
pub struct CommunityServiceConfig {
    pub max_invite_ttl: Duration,
}

pub struct CommunityService {
    repo: Arc<dyn CommunityRepository>,
    tokens: Arc<dyn TokenService>,
    clock: Arc<dyn Clock>,
    config: CommunityServiceConfig,
}

impl CommunityService {
    pub async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<crate::ports::JoinControls, AppError> {
        self.repo.get_join_controls(caller, community).await
    }
    pub async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: crate::ports::JoinControls,
    ) -> Result<(), AppError> {
        if !(0..=600).contains(&settings.join_limit)
            || !(60..=86400).contains(&settings.pause_seconds)
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_join_controls(caller, community, settings)
            .await
    }
    pub async fn get_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<crate::ports::SpamSettings, AppError> {
        self.repo.get_spam_settings(caller, community).await
    }
    pub async fn set_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: crate::ports::SpamSettings,
    ) -> Result<(), AppError> {
        if !(0..=600).contains(&settings.message_limit)
            || !(0..=600).contains(&settings.new_member_limit)
            || !(1..=720).contains(&settings.new_member_hours)
            || !(0..=100).contains(&settings.mention_limit)
            || !(0..=100).contains(&settings.duplicate_limit)
        {
            return Err(AppError::InvalidConversationRequest);
        }
        if settings.message_limit > 0 && settings.new_member_limit > settings.message_limit {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_spam_settings(caller, community, settings)
            .await
    }
    pub async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError> {
        self.repo.get_slow_mode(caller, community, channel).await
    }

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

    pub async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError> {
        if !(0..=21_600).contains(&seconds) {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_slow_mode(caller, community, channel, seconds)
            .await
    }
    pub async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        duration_seconds: i64,
    ) -> Result<(), AppError> {
        if caller == member || !(1..=2_419_200).contains(&duration_seconds) {
            return Err(AppError::InvalidConversationRequest);
        }
        let now = self.clock.now();
        self.repo
            .set_timeout(
                caller,
                community,
                member,
                now,
                now + Duration::seconds(duration_seconds),
            )
            .await
    }

    pub async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        self.repo.clear_timeout(caller, community, member).await
    }

    pub async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        query: crate::ports::TimeoutQuery,
    ) -> Result<crate::ports::TimeoutPage, AppError> {
        self.repo
            .list_timeouts(caller, community, self.clock.now(), query)
            .await
    }
    pub async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        duration_seconds: Option<i64>,
    ) -> Result<(), AppError> {
        if caller == member
            || duration_seconds.is_some_and(|seconds| !(1..=31_536_000).contains(&seconds))
        {
            return Err(AppError::InvalidConversationRequest);
        }
        let now = self.clock.now();
        let expires_at = duration_seconds.map(|seconds| now + Duration::seconds(seconds));
        self.repo
            .ban_member(caller, community, member, now, expires_at)
            .await
    }

    pub async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        query: crate::ports::BanQuery,
    ) -> Result<crate::ports::BanPage, AppError> {
        self.repo
            .list_bans(caller, community, self.clock.now(), query)
            .await
    }

    pub async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        self.repo.unban_member(caller, community, member).await
    }
    pub async fn create_report(
        &self,
        caller: UserId,
        community: CommunityId,
        target_user: Option<UserId>,
        target_message: Option<rustchat_domain::identity::MessageId>,
        reason: &str,
    ) -> Result<(), AppError> {
        let reason = reason.trim();
        if target_user.is_some() == target_message.is_some()
            || !(1..=1000).contains(&reason.chars().count())
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create_report(caller, community, target_user, target_message, reason)
            .await
    }

    pub async fn list_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        query: crate::ports::ReportQuery,
    ) -> Result<crate::ports::ReportPage, AppError> {
        self.repo.list_reports(caller, community, query).await
    }

    pub async fn moderation_history(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        query: crate::ports::ModerationHistoryQuery,
    ) -> Result<crate::ports::ModerationHistoryPage, AppError> {
        if !(1..=100).contains(&query.limit)
            || matches!((query.since, query.until), (Some(since), Some(until)) if since >= until)
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .moderation_history(caller, community, member, query)
            .await
    }

    pub async fn search_moderation_subjects(
        &self,
        caller: UserId,
        community: CommunityId,
        mut query: crate::ports::ModerationSubjectQuery,
    ) -> Result<crate::ports::ModerationSubjectPage, AppError> {
        query.search = query.search.trim().to_owned();
        if query.search.chars().count() > 32 || query.search.chars().any(char::is_control) {
            return Err(AppError::InvalidSearch);
        }
        query.limit = query.limit.clamp(1, 100);
        self.repo
            .search_moderation_subjects(caller, community, self.clock.now(), query)
            .await
    }

    pub async fn repeat_offenders(
        &self,
        caller: UserId,
        community: CommunityId,
        days: i64,
        before: Option<crate::ports::ReportCursor>,
        limit: usize,
    ) -> Result<crate::ports::RepeatOffenderPage, AppError> {
        if ![7, 30, 90].contains(&days) || !(1..=100).contains(&limit) {
            return Err(AppError::InvalidConversationRequest);
        }
        let now = self.clock.now();
        self.repo
            .repeat_offenders(
                caller,
                community,
                now,
                now - Duration::days(days),
                before,
                limit,
            )
            .await
    }

    pub async fn get_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<crate::ports::EscalationSettings, AppError> {
        self.repo.get_escalation_settings(caller, community).await
    }

    pub async fn set_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: crate::ports::EscalationSettings,
    ) -> Result<(), AppError> {
        if !(2..=100).contains(&settings.block_threshold)
            || !(1..=720).contains(&settings.window_hours)
            || !(1..=40_320).contains(&settings.timeout_minutes)
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_escalation_settings(caller, community, settings)
            .await
    }

    pub async fn escalation_suggestions(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<crate::ports::EscalationSuggestions, AppError> {
        self.repo
            .escalation_suggestions(caller, community, self.clock.now())
            .await
    }

    pub async fn dismiss_escalation_suggestion(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        if caller == member {
            return Err(AppError::NotFound);
        }
        self.repo
            .dismiss_escalation_suggestion(caller, community, member, self.clock.now())
            .await
    }

    pub async fn list_member_notes(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        before: Option<crate::ports::ReportCursor>,
        limit: usize,
    ) -> Result<crate::ports::MemberNotePage, AppError> {
        if !(1..=100).contains(&limit) {
            return Err(AppError::InvalidConversationRequest);
        }
        if caller == subject {
            return Err(AppError::NotFound);
        }
        self.repo
            .list_member_notes(caller, community, subject, before, limit)
            .await
    }

    pub async fn add_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: uuid::Uuid,
        body: &str,
    ) -> Result<(), AppError> {
        let body = body.trim();
        if !(1..=2000).contains(&body.chars().count())
            || body
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(AppError::InvalidConversationRequest);
        }
        if caller == subject {
            return Err(AppError::NotFound);
        }
        self.repo
            .add_member_note(caller, community, subject, note, body)
            .await
    }

    pub async fn delete_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: uuid::Uuid,
    ) -> Result<(), AppError> {
        if caller == subject {
            return Err(AppError::NotFound);
        }
        self.repo
            .delete_member_note(caller, community, subject, note)
            .await
    }

    pub async fn bulk_resolve_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        reports: &[uuid::Uuid],
        resolution: &str,
    ) -> Result<(), AppError> {
        let resolution = resolution.trim();
        let unique: std::collections::HashSet<_> = reports.iter().collect();
        if reports.is_empty()
            || reports.len() > 50
            || unique.len() != reports.len()
            || !(1..=1000).contains(&resolution.chars().count())
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .bulk_resolve_reports(caller, community, reports, resolution)
            .await
    }

    pub async fn resolve_report(
        &self,
        caller: UserId,
        community: CommunityId,
        report: uuid::Uuid,
        resolution: &str,
    ) -> Result<(), AppError> {
        let resolution = resolution.trim();
        if !(1..=1000).contains(&resolution.chars().count()) {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .resolve_report(caller, community, report, resolution)
            .await
    }

    pub fn new(
        repo: Arc<dyn CommunityRepository>,
        tokens: Arc<dyn TokenService>,
        clock: Arc<dyn Clock>,
        config: CommunityServiceConfig,
    ) -> Self {
        Self {
            repo,
            tokens,
            clock,
            config,
        }
    }

    pub async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError> {
        let name = name.trim();
        let description = description.trim();
        if !(2..=80).contains(&name.chars().count()) || description.chars().count() > 500 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create(owner, name, description, self.clock.now())
            .await
    }

    pub async fn list(&self, caller: UserId) -> Result<Vec<Community>, AppError> {
        self.repo.list_for_member(caller).await
    }

    pub async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError> {
        let name = name.trim();
        let description = description.trim();
        if !(2..=80).contains(&name.chars().count()) || description.chars().count() > 500 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_settings(caller, community, name, description)
            .await
    }

    pub async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
        confirmed: bool,
    ) -> Result<(), AppError> {
        if !confirmed || caller == new_owner {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .transfer_ownership(caller, community, new_owner)
            .await
    }

    pub async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
        confirmed: bool,
    ) -> Result<(), AppError> {
        if !confirmed {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo.delete_community(caller, community).await
    }

    pub async fn members(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<User>, AppError> {
        self.repo.members(caller, community).await
    }

    pub async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        mut query: crate::ports::CommunityMemberQuery,
    ) -> Result<crate::ports::CommunityMemberPage, AppError> {
        query.search = query.search.trim().to_owned();
        if query.search.chars().count() > 32 || query.search.chars().any(char::is_control) {
            return Err(AppError::InvalidSearch);
        }
        query.limit = query.limit.clamp(1, 100);
        self.repo.search_members(caller, community, query).await
    }

    pub async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError> {
        self.repo.leave(caller, community).await
    }

    pub async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        if caller == member {
            return Err(AppError::NotFound);
        }
        self.repo.remove_member(caller, community, member).await
    }

    pub async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        ttl_seconds: Option<i64>,
        max_uses: Option<i32>,
    ) -> Result<String, AppError> {
        if max_uses.is_some_and(|limit| limit < 1) {
            return Err(AppError::InvalidConversationRequest);
        }
        let expires_at = match ttl_seconds {
            Some(seconds) if seconds <= 0 => return Err(AppError::InvalidConversationRequest),
            Some(seconds) => {
                let ttl = Duration::seconds(seconds).min(self.config.max_invite_ttl);
                Some(self.clock.now() + ttl)
            }
            None => None,
        };
        let token = self.tokens.generate();
        self.repo
            .create_invite(
                caller,
                community,
                token.digest,
                self.clock.now(),
                expires_at,
                max_uses,
            )
            .await?;
        Ok(token.raw)
    }

    pub async fn join(&self, caller: UserId, invite: &str) -> Result<Community, AppError> {
        if invite.len() < 32 || invite.len() > 128 {
            return Err(AppError::NotFound);
        }
        self.repo
            .join(caller, self.tokens.digest(invite), self.clock.now())
            .await
    }

    pub async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: &str,
    ) -> Result<(), AppError> {
        if invite.len() < 32 || invite.len() > 128 {
            return Err(AppError::NotFound);
        }
        self.repo
            .revoke_invite(caller, community, self.tokens.digest(invite))
            .await
    }

    pub async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError> {
        self.repo
            .revoke_invite_by_id(caller, community, invite)
            .await
    }

    /// Audit history of one community, newest first, for callers allowed to manage it.
    pub async fn list_audit(
        &self,
        caller: UserId,
        community: CommunityId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<crate::ports::AuditPage, AppError> {
        self.repo
            .list_audit(caller, community, before, limit.clamp(1, 100))
            .await
    }

    pub async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError> {
        self.repo.list_invites(caller, community).await
    }

    #[allow(clippy::too_many_arguments)] // Mirrors the channel creation request fields.
    pub async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
    ) -> Result<Channel, AppError> {
        let name = name.trim().to_ascii_lowercase();
        let description = description.trim();
        if !(1..=64).contains(&name.len())
            || !name.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
            || description.chars().count() > 280
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create_channel(
                caller,
                community,
                &name,
                description,
                category,
                read_only,
                channel_type,
                self.clock.now(),
            )
            .await
    }

    pub async fn channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError> {
        self.repo.list_channels(caller, community).await
    }

    pub async fn can_join_voice(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<bool, AppError> {
        self.repo.can_join_voice(caller, channel).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        position: i32,
    ) -> Result<Channel, AppError> {
        let name = name.trim().to_ascii_lowercase();
        let description = description.trim();
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
            || description.chars().count() > 280
            || position < 0
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_channel(
                caller,
                channel,
                &name,
                description,
                category,
                read_only,
                position,
            )
            .await
    }

    pub async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError> {
        let name = name.trim();
        if !(1..=64).contains(&name.chars().count()) {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo.create_category(caller, community, name).await
    }

    pub async fn categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError> {
        self.repo.list_categories(caller, community).await
    }

    pub async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError> {
        let name = name.trim();
        if !(1..=64).contains(&name.chars().count()) || position < 0 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_category(caller, category, name, position)
            .await
    }

    pub async fn delete_category(
        &self,
        caller: UserId,
        category: CategoryId,
    ) -> Result<(), AppError> {
        self.repo.delete_category(caller, category).await
    }

    pub async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError> {
        self.repo.delete_channel(caller, channel).await
    }

    pub async fn create_role(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        permissions: u64,
    ) -> Result<Role, AppError> {
        let name = name.trim();
        if !(2..=32).contains(&name.chars().count()) || permissions & !ALL_PERMISSIONS != 0 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .create_role(caller, community, name, permissions)
            .await
    }

    pub async fn roles(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Role>, AppError> {
        self.repo.list_roles(caller, community).await
    }

    pub async fn update_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
        name: &str,
        permissions: u64,
        position: i32,
    ) -> Result<Role, AppError> {
        let name = name.trim();
        if !(2..=32).contains(&name.chars().count())
            || permissions & !ALL_PERMISSIONS != 0
            || position < 1
        {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .update_role(caller, community, role, name, permissions, position)
            .await
    }

    pub async fn delete_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
    ) -> Result<(), AppError> {
        self.repo.delete_role(caller, community, role).await
    }

    pub async fn assign_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        self.repo.assign_role(caller, community, member, role).await
    }

    pub async fn remove_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        self.repo.remove_role(caller, community, member, role).await
    }

    pub async fn member_role_ids(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<Vec<uuid::Uuid>, AppError> {
        self.repo.member_role_ids(caller, community, member).await
    }

    pub async fn channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
    ) -> Result<(u64, u64, i64), AppError> {
        self.repo.channel_override(caller, channel, role).await
    }

    pub async fn set_channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
        allow: u64,
        deny: u64,
        expected_revision: Option<i64>,
    ) -> Result<rustchat_domain::identity::CommunityId, AppError> {
        if expected_revision.is_some_and(|revision| revision < 0) {
            return Err(AppError::InvalidConversationRequest);
        }
        if (allow | deny) & !ALL_PERMISSIONS != 0 || allow & deny != 0 {
            return Err(AppError::InvalidConversationRequest);
        }
        self.repo
            .set_channel_override(caller, channel, role, allow, deny, expected_revision)
            .await
    }
}
