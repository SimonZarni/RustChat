//! Communities, channels, roles, members and incoming webhooks.

use async_trait::async_trait;
use rustchat_domain::{
    community::{Category, Channel, ChannelType, Community, Role},
    identity::{CategoryId, ChannelId, CommunityId, MessageId, RoleId, User, UserId, WebhookId},
    message::{Message, MessageContent},
};
use time::OffsetDateTime;

use crate::error::AppError;

use super::{
    AuditPage, BanPage, BanQuery, EscalationSettings, EscalationSuggestions, MemberNotePage,
    ModerationHistoryPage, ModerationHistoryQuery, ModerationSubjectPage, ModerationSubjectQuery,
    RepeatOffenderPage, ReportCursor, ReportPage, ReportQuery, TimeoutPage, TimeoutQuery,
    TokenDigest,
};

/// An incoming webhook as managers see it. The secret is never part of it.
#[derive(Debug, Clone)]
pub struct Webhook {
    pub id: WebhookId,
    pub community_id: CommunityId,
    pub channel_id: ChannelId,
    pub name: String,
    pub created_by: Option<UserId>,
    pub created_at: OffsetDateTime,
    pub last_used_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy)]
pub struct SpamSettings {
    pub message_limit: i32,
    pub new_member_limit: i32,
    pub new_member_hours: i32,
    pub mention_limit: i32,
    pub duplicate_limit: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct JoinControls {
    pub join_limit: i32,
    pub pause_seconds: i32,
    pub paused_until: Option<OffsetDateTime>,
}

pub struct CommunityMemberQuery {
    pub search: String,
    pub role_id: Option<RoleId>,
    pub timed_out: bool,
    pub after: Option<(String, uuid::Uuid)>,
    pub limit: usize,
}

pub struct CommunityMemberItem {
    pub user: User,
    pub timed_out: Option<bool>,
}

pub struct CommunityMemberPage {
    pub members: Vec<CommunityMemberItem>,
    pub next_cursor: Option<(String, uuid::Uuid)>,
    pub can_manage_members: bool,
}

#[async_trait]
pub trait CommunityRepository: Send + Sync {
    async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<JoinControls, AppError>;
    async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: JoinControls,
    ) -> Result<(), AppError>;
    async fn get_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<SpamSettings, AppError>;
    async fn set_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: SpamSettings,
    ) -> Result<(), AppError>;
    async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError>;
    async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError>;
    async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: TimeoutQuery,
    ) -> Result<TimeoutPage, AppError>;
    async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<(), AppError>;
    async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: BanQuery,
    ) -> Result<BanPage, AppError>;
    async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
    async fn create_report(
        &self,
        caller: UserId,
        community: CommunityId,
        target_user: Option<UserId>,
        target_message: Option<MessageId>,
        reason: &str,
    ) -> Result<(), AppError>;
    async fn moderation_history(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        query: ModerationHistoryQuery,
    ) -> Result<ModerationHistoryPage, AppError>;
    /// Current members plus anyone with a moderation record here, so former and
    /// banned members stay findable. Requires manage-members.
    async fn search_moderation_subjects(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: ModerationSubjectQuery,
    ) -> Result<ModerationSubjectPage, AppError>;
    /// Members with at least [`REPEAT_EVENT_MINIMUM`] moderation events since
    /// `since`, most recent activity first. Requires manage-members and never
    /// includes the caller.
    async fn repeat_offenders(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        since: OffsetDateTime,
        before: Option<ReportCursor>,
        limit: usize,
    ) -> Result<RepeatOffenderPage, AppError>;
    /// Requires manage-community. A community that never saved settings has the defaults.
    async fn get_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<EscalationSettings, AppError>;
    /// Requires manage-community and records an audit event.
    async fn set_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: EscalationSettings,
    ) -> Result<(), AppError>;
    /// Members the caller is allowed to time out who crossed the spam-block
    /// threshold. Requires manage-members; nothing is applied.
    async fn escalation_suggestions(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
    ) -> Result<EscalationSuggestions, AppError>;
    /// Clears a current suggestion until new blocks accumulate. Repeating it is harmless.
    async fn dismiss_escalation_suggestion(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    /// Notes about `subject`, newest first. Requires manage-members and is never
    /// available to the subject.
    async fn list_member_notes(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        before: Option<ReportCursor>,
        limit: usize,
    ) -> Result<MemberNotePage, AppError>;
    /// Idempotent by `note`: repeating the same request succeeds without a duplicate.
    async fn add_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: uuid::Uuid,
        body: &str,
    ) -> Result<(), AppError>;
    /// Only the author or the community owner may delete a note.
    async fn delete_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: uuid::Uuid,
    ) -> Result<(), AppError>;
    async fn list_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        query: ReportQuery,
    ) -> Result<ReportPage, AppError>;
    async fn bulk_resolve_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        reports: &[uuid::Uuid],
        resolution: &str,
    ) -> Result<(), AppError>;
    async fn resolve_report(
        &self,
        caller: UserId,
        community: CommunityId,
        report: uuid::Uuid,
        resolution: &str,
    ) -> Result<(), AppError>;
    /// Community audit events, newest first. Requires the community-management
    /// permission; callers without it get `NotFound`.
    async fn list_audit(
        &self,
        caller: UserId,
        community: CommunityId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError>;
    async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
        now: OffsetDateTime,
    ) -> Result<Community, AppError>;
    async fn list_for_member(&self, caller: UserId) -> Result<Vec<Community>, AppError>;
    async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError>;
    async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
    ) -> Result<(), AppError>;
    async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<(), AppError>;
    async fn members(&self, caller: UserId, community: CommunityId) -> Result<Vec<User>, AppError>;
    async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        query: CommunityMemberQuery,
    ) -> Result<CommunityMemberPage, AppError>;
    async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError>;
    async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError>;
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
    async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
        max_uses: Option<i32>,
    ) -> Result<(), AppError>;
    async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError>;
    async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
    ) -> Result<(), AppError>;
    async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError>;
    async fn join(
        &self,
        caller: UserId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Community, AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
        now: OffsetDateTime,
    ) -> Result<Channel, AppError>;
    async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError>;
    async fn list_categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError>;
    async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError>;
    async fn delete_category(&self, caller: UserId, category: CategoryId) -> Result<(), AppError>;
    async fn list_channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError>;
    async fn can_join_voice(&self, caller: UserId, channel: ChannelId) -> Result<bool, AppError>;
    #[allow(clippy::too_many_arguments)]
    async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        position: i32,
    ) -> Result<Channel, AppError>;
    async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError>;
    async fn create_role(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        permissions: u64,
    ) -> Result<Role, AppError>;
    async fn list_roles(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Role>, AppError>;
    async fn update_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
        name: &str,
        permissions: u64,
        position: i32,
    ) -> Result<Role, AppError>;
    async fn delete_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
    ) -> Result<(), AppError>;
    async fn assign_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError>;
    async fn member_role_ids(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<Vec<uuid::Uuid>, AppError>;
    async fn channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
    ) -> Result<(u64, u64, i64), AppError>;
    async fn remove_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError>;
    async fn set_channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
        allow: u64,
        deny: u64,
        expected_revision: Option<i64>,
    ) -> Result<CommunityId, AppError>;
}
