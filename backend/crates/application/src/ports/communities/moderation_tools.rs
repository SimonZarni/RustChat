//! Reports, moderation history and escalation, member notes, the audit log and spam settings.

use async_trait::async_trait;
use rustchat_domain::identity::{CommunityId, MessageId, UserId};
use time::OffsetDateTime;

use crate::error::AppError;

use crate::ports::{
    AuditPage, EscalationSettings, EscalationSuggestions, MemberNotePage, ModerationHistoryPage,
    ModerationHistoryQuery, ModerationSubjectPage, ModerationSubjectQuery, RepeatOffenderPage,
    ReportCursor, ReportPage, ReportQuery,
};

use super::SpamSettings;

#[async_trait]
pub trait CommunityModeration: Send + Sync {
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
}
