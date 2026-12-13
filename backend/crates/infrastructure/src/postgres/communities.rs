//! Communities, channels, roles and moderation.

mod channels;
mod directory;
mod membership;
mod moderation_tools;
mod roles;
mod sanctions;
mod voice_moderation;
mod webhooks;

use rustchat_application::error::AppError;
use rustchat_domain::{
    community::{Category, Channel, ChannelType, Community, Role},
    identity::{CategoryId, ChannelId, CommunityId, ConversationId, RoleId, UserId},
};
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

use super::db_error;

#[derive(Clone)]
pub struct PgCommunityRepository {
    pool: PgPool,
}

impl PgCommunityRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn cleanup_expired_report_evidence(&self) -> Result<u64, AppError> {
        let result = sqlx::query("UPDATE community_reports SET evidence_content=NULL WHERE id IN (SELECT id FROM community_reports WHERE evidence_content IS NOT NULL AND created_at < now() - interval '90 days' ORDER BY created_at,id LIMIT 1000 FOR UPDATE SKIP LOCKED)")
            .execute(&self.pool).await.map_err(db_error)?;
        Ok(result.rows_affected())
    }
}

fn community_from(row: &PgRow) -> Result<Community, AppError> {
    let count: i64 = row.try_get("member_count").map_err(db_error)?;
    Ok(Community {
        id: CommunityId::from_uuid(row.try_get("id").map_err(db_error)?),
        owner_id: UserId::from_uuid(row.try_get("owner_id").map_err(db_error)?),
        name: row.try_get("name").map_err(db_error)?,
        description: row.try_get("description").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
        member_count: usize::try_from(count).unwrap_or(usize::MAX),
    })
}

fn channel_from(row: &PgRow) -> Result<Channel, AppError> {
    let category_id: Option<Uuid> = row.try_get("category_id").map_err(db_error)?;
    let channel_type: String = row.try_get("channel_type").map_err(db_error)?;
    Ok(Channel {
        id: ChannelId::from_uuid(row.try_get("id").map_err(db_error)?),
        community_id: CommunityId::from_uuid(row.try_get("community_id").map_err(db_error)?),
        conversation_id: ConversationId::from_uuid(
            row.try_get("conversation_id").map_err(db_error)?,
        ),
        category_id: category_id.map(CategoryId::from_uuid),
        channel_type: match channel_type.as_str() {
            "voice" => ChannelType::Voice,
            "forum" => ChannelType::Forum,
            _ => ChannelType::Text,
        },
        name: row.try_get("name").map_err(db_error)?,
        description: row.try_get("description").map_err(db_error)?,
        position: row.try_get("position").map_err(db_error)?,
        read_only: row.try_get("read_only").map_err(db_error)?,
        created_at: row.try_get("created_at").map_err(db_error)?,
    })
}

fn category_from(row: &PgRow) -> Result<Category, AppError> {
    Ok(Category {
        id: CategoryId::from_uuid(row.try_get("id").map_err(db_error)?),
        community_id: CommunityId::from_uuid(row.try_get("community_id").map_err(db_error)?),
        name: row.try_get("name").map_err(db_error)?,
        position: row.try_get("position").map_err(db_error)?,
    })
}

fn role_from(row: &PgRow) -> Result<Role, AppError> {
    let permissions: i64 = row.try_get("permissions").map_err(db_error)?;
    Ok(Role {
        id: RoleId::from_uuid(row.try_get("id").map_err(db_error)?),
        community_id: CommunityId::from_uuid(row.try_get("community_id").map_err(db_error)?),
        name: row.try_get("name").map_err(db_error)?,
        position: row.try_get("position").map_err(db_error)?,
        permissions: u64::try_from(permissions).unwrap_or(0),
        is_default: row.try_get("is_default").map_err(db_error)?,
    })
}
