//! Authenticated community, text-channel and role endpoints.

mod channels;
mod directory;
mod membership;
mod moderation_tools;
mod roles;
mod sanctions;

pub use channels::*;
pub use directory::*;
pub use membership::*;
pub use moderation_tools::*;
pub use roles::*;
pub use sanctions::*;

use axum::http::StatusCode;
use rustchat_domain::{
    community::Community,
    identity::{CommunityId, UserId},
};
use serde::Serialize;
use uuid::Uuid;

use crate::{ApiError, AppState, CommunityEvent};
fn publish_community_event(state: &AppState, community_id: CommunityId, kind: &'static str) {
    state.publish_community(CommunityEvent {
        community_id: community_id.as_uuid(),
        kind,
        occurred_at: time::OffsetDateTime::now_utc(),
    });
}

async fn publish_community_notification(
    state: &AppState,
    community_id: CommunityId,
    actor: UserId,
    event_type: &'static str,
) -> Result<(), ApiError> {
    if let Some(service) = state.notifications.as_deref() {
        for (recipient, source) in service
            .community_event(community_id, actor, event_type)
            .await?
        {
            state.publish_notification(crate::NotificationEvent {
                event_id: source,
                recipient_id: recipient.as_uuid(),
                kind: "community_event".to_owned(),
                occurred_at: time::OffsetDateTime::now_utc(),
            });
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub(super) struct CommunityDto {
    id: Uuid,
    owner_id: Uuid,
    name: String,
    description: String,
    #[serde(with = "time::serde::rfc3339")]
    created_at: time::OffsetDateTime,
    member_count: usize,
}

impl From<Community> for CommunityDto {
    fn from(value: Community) -> Self {
        Self {
            id: value.id.as_uuid(),
            owner_id: value.owner_id.as_uuid(),
            name: value.name,
            description: value.description,
            created_at: value.created_at,
            member_count: value.member_count,
        }
    }
}

#[derive(Serialize)]
pub(super) struct CommunityEnvelope {
    community: CommunityDto,
}

fn community_id(raw: &str) -> Result<CommunityId, ApiError> {
    Uuid::parse_str(raw)
        .map(CommunityId::from_uuid)
        .map_err(|_| ApiError::BadRequest(StatusCode::BAD_REQUEST))
}
