//! PostgreSQL implementations of the repository ports.
//!
//! All statements are parameterized; no SQL is built from user input.

mod attachments;
mod communities;
mod conversations;
mod messages;
mod mfa;
mod notifications;
mod outbox;
mod rows;
mod sessions;
mod social;
mod users;

pub use attachments::PgAttachmentRepository;
pub use communities::PgCommunityRepository;
pub use conversations::PgConversationRepository;
pub use messages::PgMessageRepository;
pub use mfa::PgMfaRepository;
pub use notifications::PgNotificationRepository;
pub use outbox::PgOutboxRepository;
pub use sessions::PgSessionRepository;
pub use social::PgSocialRepository;
pub use users::PgUserRepository;

use std::time::Duration;

use rustchat_application::error::AppError;
use sqlx::{PgPool, postgres::PgPoolOptions};

/// Open a bounded connection pool.
pub async fn connect(database_url: &str, max_connections: u32) -> Result<PgPool, AppError> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
        .map_err(db_error)
}

/// Check that the pool can acquire a connection and execute a lightweight query.
pub async fn ready(pool: &PgPool) -> bool {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(pool)
        .await
        .is_ok()
}

/// Whether the trigram index that makes message search fast exists. Search works
/// without it, only more slowly on large histories.
pub async fn search_index_present(pool: &PgPool) -> Result<bool, AppError> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pg_indexes WHERE indexname = 'messages_content_trgm_idx')",
    )
    .fetch_one(pool)
    .await
    .map_err(db_error)
}

/// Apply all pending migrations.
pub async fn migrate(pool: &PgPool) -> Result<(), AppError> {
    crate::MIGRATOR.run(pool).await.map_err(AppError::internal)
}

pub(crate) fn db_error(error: sqlx::Error) -> AppError {
    AppError::internal(error)
}

#[cfg(test)]
mod tests;
