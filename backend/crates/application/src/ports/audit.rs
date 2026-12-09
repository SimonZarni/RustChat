//! Audit-log records.

use rustchat_domain::identity::UserId;
use time::OffsetDateTime;

/// A user as named in an audit entry. The username is as currently stored, so a
/// deleted account appears under its tombstone name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditUser {
    pub id: UserId,
    pub username: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEvent {
    pub id: rustchat_domain::identity::AuditEventId,
    pub event_type: String,
    pub actor: Option<AuditUser>,
    /// The account acted upon (instance audit only).
    pub target: Option<AuditUser>,
    pub details: serde_json::Value,
    pub created_at: OffsetDateTime,
}

/// One newest-first page of audit events; `next_cursor` is the id to pass as
/// `before` to continue, present only when more events exist.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditPage {
    pub events: Vec<AuditEvent>,
    pub next_cursor: Option<rustchat_domain::identity::AuditEventId>,
}
