//! Reports, moderation history and escalation, member notes, the audit log and spam settings.

use rustchat_domain::identity::{CommunityId, UserId};
use time::Duration;

use crate::error::AppError;

use super::CommunityService;

impl CommunityService {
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
}
