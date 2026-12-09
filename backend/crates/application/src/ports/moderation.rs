//! Reports, moderation history, escalation, bans and timeouts.

use time::OffsetDateTime;

#[derive(Debug, Clone, Copy)]
pub enum ReportStatus {
    Open,
    Resolved,
    All,
}

#[derive(Debug, Clone, Copy)]
pub enum ReportKind {
    User,
    Message,
}

#[derive(Debug, Clone, Copy)]
pub struct ReportCursor {
    pub created_at: OffsetDateTime,
    pub id: uuid::Uuid,
}

impl ReportCursor {
    pub fn encode(self) -> String {
        format!(
            "{}_{}",
            self.created_at.unix_timestamp_nanos() / 1_000,
            self.id
        )
    }
    pub fn decode(raw: &str) -> Option<Self> {
        let (micros, id) = raw.split_once('_')?;
        let nanos = micros.parse::<i128>().ok()?.checked_mul(1_000)?;
        Some(Self {
            created_at: OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?,
            id: uuid::Uuid::parse_str(id).ok()?,
        })
    }
}

pub struct ReportQuery {
    pub status: ReportStatus,
    pub kind: Option<ReportKind>,
    pub after: Option<ReportCursor>,
    pub limit: usize,
}

pub struct ReportPage {
    pub reports: Vec<CommunityReport>,
    pub next_cursor: Option<ReportCursor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModerationCategory {
    Reports,
    Bans,
    Timeouts,
    Removals,
    Spam,
}

pub struct ModerationHistoryQuery {
    pub category: Option<ModerationCategory>,
    /// Inclusive lower bound.
    pub since: Option<OffsetDateTime>,
    /// Exclusive upper bound.
    pub until: Option<OffsetDateTime>,
    pub before: Option<ReportCursor>,
    pub limit: usize,
}

pub struct ModerationSubjectQuery {
    pub search: String,
    pub after: Option<(String, uuid::Uuid)>,
    pub limit: usize,
}

#[derive(serde::Serialize)]
pub struct ModerationSubject {
    pub id: uuid::Uuid,
    pub username: String,
    /// `member`, `banned` or `former`.
    pub status: String,
}

pub struct ModerationSubjectPage {
    pub members: Vec<ModerationSubject>,
    pub next_cursor: Option<(String, uuid::Uuid)>,
}

/// Events needed in the period before a member is listed. A burst of blocked
/// messages within a minute is stored, and counted, as one event.
pub const REPEAT_EVENT_MINIMUM: i64 = 3;

/// Plain counts for a moderator to judge; deliberately not a score.
#[derive(serde::Serialize)]
pub struct RepeatOffender {
    pub id: uuid::Uuid,
    pub username: String,
    /// `member`, `banned` or `former`.
    pub status: String,
    pub open_reports: i64,
    pub resolved_reports: i64,
    /// Distinct people behind those reports.
    pub reporters: i64,
    pub blocked_attempts: i64,
    pub timeouts: i64,
    pub bans: i64,
    pub removals: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_event_at: OffsetDateTime,
}

pub struct RepeatOffenderPage {
    pub members: Vec<RepeatOffender>,
    pub next_cursor: Option<ReportCursor>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationSettings {
    pub enabled: bool,
    /// Spam-block records within the window that raise a suggestion.
    pub block_threshold: i32,
    pub window_hours: i32,
    /// The timeout length offered to the moderator.
    pub timeout_minutes: i32,
}

impl Default for EscalationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            block_threshold: 3,
            window_hours: 24,
            timeout_minutes: 60,
        }
    }
}

#[derive(serde::Serialize)]
pub struct EscalationSuggestion {
    pub id: uuid::Uuid,
    pub username: String,
    pub block_records: i64,
    pub blocked_attempts: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_blocked_at: OffsetDateTime,
}

#[derive(serde::Serialize)]
pub struct EscalationSuggestions {
    #[serde(flatten)]
    pub settings: EscalationSettingsSummary,
    pub members: Vec<EscalationSuggestion>,
}

/// The settings a moderator needs to read a suggestion.
#[derive(serde::Serialize)]
pub struct EscalationSettingsSummary {
    pub enabled: bool,
    pub window_hours: i32,
    pub timeout_minutes: i32,
}

#[derive(serde::Serialize)]
pub struct MemberNote {
    pub id: uuid::Uuid,
    pub author_username: Option<String>,
    pub body: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub can_delete: bool,
}

pub struct MemberNotePage {
    pub notes: Vec<MemberNote>,
    pub next_cursor: Option<ReportCursor>,
}

pub struct ModerationHistoryPage {
    pub entries: Vec<ModerationHistoryEntry>,
    pub next_cursor: Option<ReportCursor>,
}

#[derive(serde::Serialize)]
pub struct ModerationHistoryEntry {
    pub id: uuid::Uuid,
    pub event_type: String,
    pub details: serde_json::Value,
    /// Who took the action. Absent for reports and automated blocks.
    pub actor_username: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub struct CommunityReport {
    pub id: uuid::Uuid,
    pub reporter_id: Option<uuid::Uuid>,
    pub target_user_id: Option<uuid::Uuid>,
    pub target_message_id: Option<uuid::Uuid>,
    pub target_kind: String,
    pub target_username: Option<String>,
    pub channel_name: Option<String>,
    pub message_content: Option<String>,
    pub evidence_content: Option<String>,
    pub reason: String,
    pub created_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolved_by: Option<uuid::Uuid>,
    pub resolution: Option<String>,
}

#[derive(Clone, Copy)]
pub enum BanKind {
    All,
    Permanent,
    Temporary,
}

pub struct BanQuery {
    pub after: Option<ReportCursor>,
    pub kind: BanKind,
    pub search: String,
    pub limit: usize,
}

pub struct BanPage {
    pub bans: Vec<CommunityBan>,
    pub next_cursor: Option<ReportCursor>,
}

pub struct CommunityBan {
    pub user_id: uuid::Uuid,
    pub username: String,
    pub created_at: OffsetDateTime,
    pub expires_at: Option<OffsetDateTime>,
}

pub struct TimeoutQuery {
    pub after: Option<ReportCursor>,
    pub search: String,
    pub within_hours: Option<i32>,
    pub limit: usize,
}

pub struct TimeoutPage {
    pub timeouts: Vec<CommunityTimeout>,
    pub next_cursor: Option<ReportCursor>,
}

pub struct CommunityTimeout {
    pub user_id: uuid::Uuid,
    pub username: String,
    pub expires_at: OffsetDateTime,
}
