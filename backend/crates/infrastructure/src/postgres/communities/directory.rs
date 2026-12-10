//! Creating, listing, updating, transferring and deleting communities.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    community::Community,
    identity::{CommunityId, UserId},
};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::CommunityDirectory;

use super::{PgCommunityRepository, community_from};

#[async_trait]
impl CommunityDirectory for PgCommunityRepository {
    async fn create(
        &self,
        owner: UserId,
        name: &str,
        description: &str,
        now: OffsetDateTime,
    ) -> Result<Community, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO communities (id, owner_id, name, description, created_at) VALUES ($1, $2, $3, $4, $5)")
            .bind(id).bind(owner.as_uuid()).bind(name).bind(description).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query(
            "INSERT INTO community_members (community_id, user_id, joined_at) VALUES ($1, $2, $3)",
        )
        .bind(id)
        .bind(owner.as_uuid())
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        let default_role = Uuid::now_v7();
        sqlx::query("INSERT INTO community_roles (id, community_id, name, position, permissions, is_default) VALUES ($1, $2, 'everyone', 0, 705, true)")
            .bind(default_role).bind(id).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO community_member_roles (community_id, user_id, role_id) VALUES ($1, $2, $3)")
            .bind(id).bind(owner.as_uuid()).bind(default_role).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Community {
            id: CommunityId::from_uuid(id),
            owner_id: owner,
            name: name.to_owned(),
            description: description.to_owned(),
            created_at: now,
            member_count: 1,
        })
    }

    async fn list_for_member(&self, caller: UserId) -> Result<Vec<Community>, AppError> {
        let rows = sqlx::query("SELECT c.id, c.owner_id, c.name, c.description, c.created_at, count(m.user_id)::bigint AS member_count FROM communities c JOIN community_members access ON access.community_id = c.id AND access.user_id = $1 JOIN community_members m ON m.community_id = c.id GROUP BY c.id ORDER BY c.created_at, c.id")
            .bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(community_from).collect()
    }

    async fn update_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
    ) -> Result<Community, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("UPDATE communities c SET name=$3, description=$4 WHERE c.id=$1 AND community_has_permission($2,c.id,2) RETURNING c.id,c.owner_id,c.name,c.description,c.created_at,(SELECT count(*)::bigint FROM community_members m WHERE m.community_id=c.id) AS member_count")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(name).bind(description).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'settings.updated',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"name":name,"description":description})).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        community_from(&row)
    }

    async fn transfer_ownership(
        &self,
        caller: UserId,
        community: CommunityId,
        new_owner: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Option<Uuid> =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner != Some(caller.as_uuid()) {
            return Err(AppError::NotFound);
        }
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM community_members WHERE community_id=$1 AND user_id=$2)",
        )
        .bind(community.as_uuid())
        .bind(new_owner.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if !member {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'ownership.transferred',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"previous_owner":caller.as_uuid(),"new_owner":new_owner.as_uuid()})).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("UPDATE communities SET owner_id=$2 WHERE id=$1")
            .bind(community.as_uuid())
            .bind(new_owner.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn delete_community(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Option<Uuid> =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner != Some(caller.as_uuid()) {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,created_at) VALUES($1,$2,$3,'community.deleted',now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM conversations WHERE id IN (SELECT conversation_id FROM community_channels WHERE community_id=$1)")
            .bind(community.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM communities WHERE id=$1")
            .bind(community.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
}
