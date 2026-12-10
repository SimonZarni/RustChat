//! Members, invites, joining and join controls.

use async_trait::async_trait;
use rustchat_application::{error::AppError, ports::TokenDigest};
use rustchat_domain::{
    community::Community,
    identity::{CommunityId, User, UserId},
};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::{db_error, rows::user_from};
use rustchat_application::ports::CommunityMembership;

use super::{PgCommunityRepository, community_from};

#[async_trait]
impl CommunityMembership for PgCommunityRepository {
    async fn get_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<rustchat_application::ports::JoinControls, AppError> {
        let row = sqlx::query("SELECT join_limit,join_pause_seconds,joins_paused_until FROM communities WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok(rustchat_application::ports::JoinControls {
            join_limit: row.try_get("join_limit").map_err(db_error)?,
            pause_seconds: row.try_get("join_pause_seconds").map_err(db_error)?,
            paused_until: row.try_get("joins_paused_until").map_err(db_error)?,
        })
    }

    async fn set_join_controls(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: rustchat_application::ports::JoinControls,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let updated = sqlx::query("UPDATE communities SET join_limit=$3,join_pause_seconds=$4,joins_paused_until=NULL WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.join_limit).bind(settings.pause_seconds).execute(&mut *tx).await.map_err(db_error)?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM community_join_attempts WHERE community_id=$1")
            .bind(community.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'join.settings_updated',jsonb_build_object('join_limit',$4::int,'pause_seconds',$5::int),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.join_limit).bind(settings.pause_seconds).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    async fn members(&self, caller: UserId, community: CommunityId) -> Result<Vec<User>, AppError> {
        let rows = sqlx::query("SELECT u.id, u.username, u.created_at FROM users u JOIN community_members target ON target.user_id = u.id JOIN community_members access ON access.community_id = target.community_id AND access.user_id = $2 WHERE target.community_id = $1 ORDER BY u.username")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        if rows.is_empty() {
            return Err(AppError::NotFound);
        }
        rows.iter()
            .map(|row| user_from(row, "id", "username", "created_at"))
            .collect()
    }

    async fn search_members(
        &self,
        caller: UserId,
        community: CommunityId,
        query: rustchat_application::ports::CommunityMemberQuery,
    ) -> Result<rustchat_application::ports::CommunityMemberPage, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let can_manage: Option<bool> = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) FROM community_members WHERE community_id=$2 AND user_id=$1")
            .bind(caller.as_uuid()).bind(community.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let can_manage = can_manage.ok_or(AppError::NotFound)?;
        if query.timed_out && !can_manage {
            return Err(AppError::NotFound);
        }
        let pattern = format!(
            "%{}%",
            rustchat_application::search::escape_like(&query.search)
        );
        let rows = sqlx::query("SELECT u.id,u.username,u.created_at,CASE WHEN $3 AND community_has_permission($2,$1,16) THEN EXISTS(SELECT 1 FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=u.id AND t.expires_at>now()) ELSE NULL END AS timed_out FROM community_members m JOIN users u ON u.id=m.user_id WHERE m.community_id=$1 AND EXISTS(SELECT 1 FROM community_members access WHERE access.community_id=$1 AND access.user_id=$2) AND u.username ILIKE $4 AND ($5::uuid IS NULL OR EXISTS(SELECT 1 FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id AND r.community_id=mr.community_id WHERE mr.community_id=$1 AND mr.user_id=u.id AND r.id=$5)) AND (NOT $6 OR (community_has_permission($2,$1,16) AND EXISTS(SELECT 1 FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=u.id AND t.expires_at>now()))) AND ($7::text IS NULL OR (u.username,u.id)>($7,$8)) ORDER BY u.username,u.id LIMIT $9")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(can_manage).bind(pattern).bind(query.role_id.map(|id| id.as_uuid())).bind(query.timed_out).bind(query.after.as_ref().map(|v|v.0.as_str())).bind(query.after.as_ref().map(|v|v.1)).bind((query.limit + 1) as i64).fetch_all(&mut *tx).await.map_err(db_error)?;
        let has_more = rows.len() > query.limit;
        let members = rows
            .iter()
            .take(query.limit)
            .map(|row| {
                Ok(rustchat_application::ports::CommunityMemberItem {
                    user: user_from(row, "id", "username", "created_at")?,
                    timed_out: row.try_get("timed_out").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if has_more {
            members.last().map(|item| {
                (
                    item.user.username.as_str().to_owned(),
                    item.user.id.as_uuid(),
                )
            })
        } else {
            None
        };
        tx.commit().await.map_err(db_error)?;
        Ok(rustchat_application::ports::CommunityMemberPage {
            members,
            next_cursor,
            can_manage_members: can_manage,
        })
    }

    async fn leave(&self, caller: UserId, community: CommunityId) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM communities WHERE id = $1 AND owner_id = $2)",
        )
        .bind(community.as_uuid())
        .bind(caller.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if owner {
            return Err(AppError::CommunityOwnerCannotLeave);
        }
        let deleted =
            sqlx::query("DELETE FROM community_members WHERE community_id = $1 AND user_id = $2")
                .bind(community.as_uuid())
                .bind(caller.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM conversation_members cm USING community_channels ch WHERE ch.conversation_id = cm.conversation_id AND ch.community_id = $1 AND cm.user_id = $2")
            .bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn remove_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let community_row = sqlx::query("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
            .bind(community.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let owner_id: Uuid = community_row.try_get("owner_id").map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) AND EXISTS (SELECT 1 FROM community_members WHERE community_id=$2 AND user_id=$3) AND $1 <> $3 AND $3 <> $4")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .bind(member.as_uuid())
            .bind(owner_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("DELETE FROM conversation_members cm USING community_channels ch WHERE ch.conversation_id=cm.conversation_id AND ch.community_id=$1 AND cm.user_id=$2")
            .bind(community.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM community_members WHERE community_id=$1 AND user_id=$2")
            .bind(community.as_uuid())
            .bind(member.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let details = serde_json::json!({"removed_user_id": member.as_uuid()});
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.removed',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(details).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn create_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
        max_uses: Option<i32>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let id = Uuid::now_v7();
        let result = sqlx::query("INSERT INTO community_invites (id, community_id, token_hash, created_by, created_at, expires_at, max_uses) SELECT $1, c.id, $2, $3, $4, $5, $6 FROM communities c WHERE c.id = $7 AND community_has_permission($3, c.id, 32)")
            .bind(id).bind(token_digest.0.to_vec()).bind(caller.as_uuid()).bind(now).bind(expires_at).bind(max_uses).bind(community.as_uuid())
            .execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'invite.created',$4,$5)")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"invite_id":id,"expires_at":expires_at.map(|value| value.to_string()),"max_uses":max_uses})).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn revoke_invite(
        &self,
        caller: UserId,
        community: CommunityId,
        token_digest: TokenDigest,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 32)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let result = sqlx::query("UPDATE community_invites SET revoked_at = now() WHERE community_id = $1 AND token_hash = $2 AND revoked_at IS NULL")
            .bind(community.as_uuid()).bind(token_digest.0.to_vec()).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,created_at) VALUES($1,$2,$3,'invite.revoked',now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn revoke_invite_by_id(
        &self,
        caller: UserId,
        community: CommunityId,
        invite: rustchat_domain::identity::InviteId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result = sqlx::query("UPDATE community_invites SET revoked_at = now() WHERE community_id = $1 AND id = $2 AND revoked_at IS NULL AND community_has_permission($3, community_id, 32)")
            .bind(community.as_uuid()).bind(invite.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,created_at) VALUES($1,$2,$3,'invite.revoked',now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_invites(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<rustchat_domain::community::Invite>, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 32)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT i.id, i.community_id, i.created_by, i.created_at, i.expires_at, i.max_uses, i.use_count, i.revoked_at FROM community_invites i WHERE i.community_id = $1 AND community_has_permission($2, i.community_id, 32) ORDER BY i.created_at DESC, i.id DESC")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                Ok(rustchat_domain::community::Invite {
                    id: rustchat_domain::identity::InviteId::from_uuid(
                        row.try_get("id").map_err(db_error)?,
                    ),
                    community_id: CommunityId::from_uuid(
                        row.try_get("community_id").map_err(db_error)?,
                    ),
                    created_by: UserId::from_uuid(row.try_get("created_by").map_err(db_error)?),
                    created_at: row.try_get("created_at").map_err(db_error)?,
                    expires_at: row.try_get("expires_at").map_err(db_error)?,
                    max_uses: row.try_get("max_uses").map_err(db_error)?,
                    use_count: row.try_get("use_count").map_err(db_error)?,
                    revoked_at: row.try_get("revoked_at").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn join(
        &self,
        caller: UserId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Community, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT i.id, i.community_id, i.expires_at, i.max_uses, i.use_count, i.revoked_at, c.owner_id, c.name, c.description, c.created_at FROM community_invites i JOIN communities c ON c.id = i.community_id WHERE i.token_hash = $1 FOR UPDATE OF i")
            .bind(token_digest.0.to_vec()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let community_id: Uuid = row.try_get("community_id").map_err(db_error)?;
        let controls = sqlx::query("SELECT join_limit,join_pause_seconds,joins_paused_until FROM communities WHERE id=$1 FOR UPDATE")
            .bind(community_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let banned: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_bans WHERE community_id=$1 AND user_id=$2 AND (expires_at IS NULL OR expires_at>$3))").bind(community_id).bind(caller.as_uuid()).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
        if banned {
            return Err(AppError::NotFound);
        }
        let already_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
            .bind(community_id).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !already_member {
            let expires_at: Option<OffsetDateTime> = row.try_get("expires_at").map_err(db_error)?;
            let revoked_at: Option<OffsetDateTime> = row.try_get("revoked_at").map_err(db_error)?;
            let max_uses: Option<i32> = row.try_get("max_uses").map_err(db_error)?;
            let uses: i32 = row.try_get("use_count").map_err(db_error)?;
            if revoked_at.is_some()
                || expires_at.is_some_and(|expires| expires <= now)
                || max_uses.is_some_and(|limit| uses >= limit)
            {
                return Err(AppError::NotFound);
            }
            let join_limit: i32 = controls.try_get("join_limit").map_err(db_error)?;
            if join_limit > 0 {
                let paused_until: Option<OffsetDateTime> =
                    controls.try_get("joins_paused_until").map_err(db_error)?;
                if let Some(until) = paused_until.filter(|until| *until > now) {
                    return Err(AppError::JoinPaused {
                        retry_after_secs: u64::try_from((until - now).whole_seconds().max(1))
                            .unwrap_or(1),
                    });
                }
                sqlx::query("DELETE FROM community_join_attempts WHERE community_id=$1 AND joined_at <= $2 - interval '1 minute'").bind(community_id).bind(now).execute(&mut *tx).await.map_err(db_error)?;
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM community_join_attempts WHERE community_id=$1",
                )
                .bind(community_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
                if count >= i64::from(join_limit) {
                    let pause_seconds: i32 =
                        controls.try_get("join_pause_seconds").map_err(db_error)?;
                    sqlx::query("UPDATE communities SET joins_paused_until=$2 + $3 * interval '1 second' WHERE id=$1").bind(community_id).bind(now).bind(pause_seconds).execute(&mut *tx).await.map_err(db_error)?;
                    sqlx::query("INSERT INTO community_audit_log(id,community_id,event_type,details,created_at) VALUES($1,$2,'join.paused',jsonb_build_object('join_limit',$3::int,'pause_seconds',$4::int),$5)").bind(Uuid::now_v7()).bind(community_id).bind(join_limit).bind(pause_seconds).bind(now).execute(&mut *tx).await.map_err(db_error)?;
                    tx.commit().await.map_err(db_error)?;
                    return Err(AppError::JoinPaused {
                        retry_after_secs: u64::try_from(pause_seconds).unwrap_or(60),
                    });
                }
                sqlx::query("INSERT INTO community_join_attempts(id,community_id,joined_at) VALUES($1,$2,$3)").bind(Uuid::now_v7()).bind(community_id).bind(now).execute(&mut *tx).await.map_err(db_error)?;
            }
            sqlx::query("INSERT INTO community_members (community_id, user_id, joined_at) VALUES ($1, $2, $3)")
                .bind(community_id).bind(caller.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
            let default_role: Uuid = sqlx::query_scalar(
                "SELECT id FROM community_roles WHERE community_id = $1 AND is_default",
            )
            .bind(community_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            sqlx::query("INSERT INTO community_member_roles (community_id, user_id, role_id) VALUES ($1, $2, $3)")
                .bind(community_id).bind(caller.as_uuid()).bind(default_role).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) SELECT conversation_id, $2, $3 FROM community_channels WHERE community_id = $1 ON CONFLICT DO NOTHING")
                .bind(community_id).bind(caller.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("UPDATE community_invites SET use_count = use_count + 1 WHERE id = $1")
                .bind(row.try_get::<Uuid, _>("id").map_err(db_error)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let row = sqlx::query("SELECT c.id, c.owner_id, c.name, c.description, c.created_at, count(m.user_id)::bigint AS member_count FROM communities c JOIN community_members access ON access.community_id = c.id AND access.user_id = $2 JOIN community_members m ON m.community_id = c.id WHERE c.id = $1 GROUP BY c.id")
            .bind(community_id).bind(caller.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        community_from(&row)
    }
}
