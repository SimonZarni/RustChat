//! RustChat infrastructure: implementations of application ports.

pub mod attachments;
pub mod cluster;
pub mod email;
pub mod livekit;
pub mod mfa;
mod moderation;
pub mod outgoing_webhooks;
pub mod postgres;
pub mod ratelimit;
pub mod scanner;
pub mod security;
pub mod web_push;
mod web_push_encryption;

/// Embedded versioned migrations (`backend/migrations`). Keep this module
/// source updated when adding migrations so the compile-time embed refreshes.
/// Current schema includes 0069_draft_attachments.sql.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");
