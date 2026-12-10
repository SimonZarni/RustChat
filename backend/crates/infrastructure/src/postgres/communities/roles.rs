//! Roles and channel permission overrides.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    community::Role,
    identity::{ChannelId, CommunityId, RoleId, UserId},
};
use sqlx::Row;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::CommunityRoles;

use super::{PgCommunityRepository, role_from};

#[async_trait]
impl CommunityRoles for PgCommunityRepository {
    async fn create_role(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        permissions: u64,
    ) -> Result<Role, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 8) AND (($3::bigint & ~community_permissions($1, $2)) = 0)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(permissions as i64).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let position: i32 = sqlx::query_scalar(
            "SELECT COALESCE(max(position) + 1, 1) FROM community_roles WHERE community_id = $1",
        )
        .bind(community.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO community_roles (id, community_id, name, position, permissions) VALUES ($1, $2, $3, $4, $5)")
            .bind(id).bind(community.as_uuid()).bind(name).bind(position).bind(permissions as i64).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Role {
            id: RoleId::from_uuid(id),
            community_id: community,
            name: name.to_owned(),
            position,
            permissions,
            is_default: false,
        })
    }

    async fn list_roles(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Role>, AppError> {
        let is_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !is_member {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT id, community_id, name, position, permissions, is_default FROM community_roles WHERE community_id = $1 ORDER BY position, id")
            .bind(community.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(role_from).collect()
    }

    async fn update_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
        name: &str,
        permissions: u64,
        requested_position: i32,
    ) -> Result<Role, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let allowed: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,8) AND EXISTS (SELECT 1 FROM community_roles target WHERE target.id=$3 AND target.community_id=$2 AND NOT target.is_default AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR target.position > COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default), 0)) AND (($4::bigint & ~community_permissions($1,$2)) = 0) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR $5 > COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default), 0)))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(role.as_uuid()).bind(permissions as i64).bind(requested_position).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let row = sqlx::query("SELECT id FROM community_roles WHERE community_id=$1 AND NOT is_default ORDER BY position,id FOR UPDATE")
            .bind(community.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut ids: Vec<Uuid> = row
            .iter()
            .map(|r| r.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        let old = ids
            .iter()
            .position(|id| *id == role.as_uuid())
            .ok_or(AppError::NotFound)?;
        ids.remove(old);
        let position = usize::try_from(requested_position - 1)
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(position, role.as_uuid());
        sqlx::query("UPDATE community_roles SET position = position + $2 WHERE community_id=$1 AND NOT is_default")
            .bind(community.as_uuid()).bind(i32::try_from(ids.len() + 1).map_err(AppError::internal)?)
            .execute(&mut *tx).await.map_err(db_error)?;
        for (index, role_id) in ids.iter().enumerate() {
            sqlx::query("UPDATE community_roles SET position=$2 WHERE id=$1")
                .bind(role_id)
                .bind(i32::try_from(index + 1).map_err(AppError::internal)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let updated = sqlx::query("UPDATE community_roles SET name=$3,permissions=$4 WHERE community_id=$1 AND id=$2 RETURNING id,community_id,name,position,permissions,is_default")
            .bind(community.as_uuid()).bind(role.as_uuid()).bind(name).bind(permissions as i64).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        role_from(&updated)
    }

    async fn delete_role(
        &self,
        caller: UserId,
        community: CommunityId,
        role: RoleId,
    ) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM community_roles r WHERE r.id=$3 AND r.community_id=$2 AND NOT r.is_default AND community_has_permission($1,$2,8) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR r.position > COALESCE((SELECT min(own.position) FROM community_member_roles mr JOIN community_roles own ON own.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT own.is_default),0))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(role.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn assign_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 16) AND EXISTS (SELECT 1 FROM community_members m JOIN community_roles r ON r.community_id = m.community_id WHERE m.community_id = $2 AND m.user_id = $3 AND r.id = $4) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id = $2 AND c.owner_id = $1) OR (SELECT r.position FROM community_roles r WHERE r.id = $4 AND r.community_id = $2) > COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id = mr.role_id WHERE mr.community_id = $2 AND mr.user_id = $1 AND NOT r.is_default), 0))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(role.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_member_roles (community_id, user_id, role_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
            .bind(community.as_uuid()).bind(member.as_uuid()).bind(role.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        Ok(())
    }

    async fn remove_role(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        role: RoleId,
    ) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM community_member_roles mr USING community_roles target WHERE mr.community_id=$2 AND mr.user_id=$3 AND mr.role_id=$4 AND target.id=mr.role_id AND NOT target.is_default AND community_has_permission($1,$2,16) AND (EXISTS (SELECT 1 FROM communities c WHERE c.id=$2 AND c.owner_id=$1) OR target.position > COALESCE((SELECT min(own.position) FROM community_member_roles own_mr JOIN community_roles own ON own.id=own_mr.role_id WHERE own_mr.community_id=$2 AND own_mr.user_id=$1 AND NOT own.is_default),0))")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(role.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn member_role_ids(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<Vec<Uuid>, AppError> {
        sqlx::query_scalar("SELECT ARRAY(SELECT mr.role_id FROM community_member_roles mr WHERE mr.community_id=$2 AND mr.user_id=$3 ORDER BY mr.role_id) FROM community_members m WHERE m.community_id=$2 AND m.user_id=$3 AND community_has_permission($1,$2,16)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)
    }

    async fn channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
    ) -> Result<(u64, u64, i64), AppError> {
        let row = sqlx::query("SELECT COALESCE(o.allow_permissions,0)::bigint AS allow, COALESCE(o.deny_permissions,0)::bigint AS deny, COALESCE(o.revision,0)::bigint AS revision FROM community_channels c JOIN community_roles r ON r.id=$3 AND r.community_id=c.community_id LEFT JOIN channel_role_overrides o ON o.channel_id=c.id AND o.role_id=r.id WHERE c.id=$2 AND community_has_permission($1,c.community_id,4)")
            .bind(caller.as_uuid()).bind(channel.as_uuid()).bind(role.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let allow: i64 = row.try_get("allow").map_err(db_error)?;
        let deny: i64 = row.try_get("deny").map_err(db_error)?;
        Ok((
            allow as u64,
            deny as u64,
            row.try_get("revision").map_err(db_error)?,
        ))
    }

    async fn set_channel_override(
        &self,
        caller: UserId,
        channel: ChannelId,
        role: RoleId,
        allow: u64,
        deny: u64,
        expected_revision: Option<i64>,
    ) -> Result<CommunityId, AppError> {
        let community_id: Uuid = sqlx::query_scalar("SELECT c.community_id FROM community_channels c JOIN community_roles r ON r.id = $3 AND r.community_id = c.community_id WHERE c.id = $2 AND community_has_permission($1, c.community_id, 4) AND ((($4::bigint | $5::bigint) & ~community_permissions($1, c.community_id)) = 0)")
            .bind(caller.as_uuid()).bind(channel.as_uuid()).bind(role.as_uuid()).bind(allow as i64).bind(deny as i64).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let result = sqlx::query("INSERT INTO channel_role_overrides (channel_id, role_id, allow_permissions, deny_permissions, revision) SELECT $1, $2, $3, $4, 1 WHERE $5::bigint IS NULL OR $5=0 OR EXISTS (SELECT 1 FROM channel_role_overrides WHERE channel_id=$1 AND role_id=$2) ON CONFLICT (channel_id, role_id) DO UPDATE SET allow_permissions = EXCLUDED.allow_permissions, deny_permissions = EXCLUDED.deny_permissions, revision = channel_role_overrides.revision + 1 WHERE $5::bigint IS NULL OR channel_role_overrides.revision=$5")
            .bind(channel.as_uuid()).bind(role.as_uuid()).bind(allow as i64).bind(deny as i64).bind(expected_revision).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::ChannelOverrideConflict);
        }
        Ok(CommunityId::from_uuid(community_id))
    }
}
