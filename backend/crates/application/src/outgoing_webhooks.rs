//! Management interface for operator-configured outgoing integrations.
use crate::error::AppError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Serialize)]
pub struct OutgoingWebhook {
    pub id: Uuid,
    pub name: String,
    pub destination_host: String,
    pub events: Vec<String>,
    pub enabled: bool,
    pub dropped_events: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: time::OffsetDateTime,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateOutgoingWebhook {
    pub name: String,
    pub destination: String,
    pub events: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateOutgoingWebhook {
    pub enabled: bool,
    pub events: Vec<String>,
}

#[derive(Serialize)]
pub struct Delivery {
    pub id: Uuid,
    pub event_type: String,
    pub attempts: i32,
    pub outcome: Option<String>,
    pub last_status: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: time::OffsetDateTime,
}

#[async_trait]
pub trait OutgoingWebhooks: Send + Sync {
    async fn create(
        &self,
        user: Uuid,
        community: Uuid,
        input: CreateOutgoingWebhook,
    ) -> Result<(OutgoingWebhook, String), AppError>;
    async fn list(&self, user: Uuid, community: Uuid) -> Result<Vec<OutgoingWebhook>, AppError>;
    async fn delete(&self, user: Uuid, community: Uuid, webhook: Uuid) -> Result<(), AppError>;
    async fn update(
        &self,
        user: Uuid,
        community: Uuid,
        webhook: Uuid,
        input: UpdateOutgoingWebhook,
    ) -> Result<(), AppError>;
    async fn deliveries(
        &self,
        user: Uuid,
        community: Uuid,
        webhook: Uuid,
        before: Option<Uuid>,
    ) -> Result<Vec<Delivery>, AppError>;
}
