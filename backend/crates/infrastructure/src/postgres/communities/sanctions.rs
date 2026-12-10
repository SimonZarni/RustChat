//! Bans and timeouts.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::identity::{CommunityId, UserId};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::CommunitySanctions;

use super::PgCommunityRepository;

#[async_trait]
impl CommunitySanctions for PgCommunityRepository {
    async fn set_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        sqlx::query("SELECT id FROM community_roles WHERE community_id=$1 ORDER BY id FOR SHARE")
            .bind(community.as_uuid())
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT user_id FROM community_members WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        sqlx::query("SELECT role_id FROM community_member_roles WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id,role_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        let rank: Option<i32> = sqlx::query_scalar("SELECT COALESCE(min(r.position) FILTER (WHERE NOT r.is_default),2147483647) FROM community_members m LEFT JOIN community_member_roles mr ON mr.community_id=m.community_id AND mr.user_id=m.user_id LEFT JOIN community_roles r ON r.id=mr.role_id WHERE m.community_id=$1 AND m.user_id=$2 GROUP BY m.user_id").bind(community.as_uuid()).bind(member.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let rank = rank.ok_or(AppError::NotFound)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) AND $1<>$3 AND $3<>$4 AND ($1=$4 OR COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default),2147483647)<$5)").bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(owner).bind(rank).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_timeouts(community_id,user_id,created_by,created_at,expires_at,target_rank) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(community_id,user_id) DO UPDATE SET created_by=EXCLUDED.created_by,created_at=EXCLUDED.created_at,expires_at=EXCLUDED.expires_at,target_rank=EXCLUDED.target_rank").bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(now).bind(expires_at).bind(rank).execute(&mut *tx).await.map_err(db_error)?;
        let details =
            serde_json::json!({"user_id":member.as_uuid(),"expires_at":expires_at.to_string()});
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.timed_out',$4,$5)").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(details).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn clear_timeout(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        let result = sqlx::query("DELETE FROM community_timeouts t WHERE t.community_id=$1 AND t.user_id=$2 AND community_has_permission($3,$1,16) AND ($3=$4 OR (t.target_rank=2147483647 AND EXISTS (SELECT 1 FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$1 AND mr.user_id=$3 AND NOT r.is_default)))").bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(owner).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.timeout_cleared',jsonb_build_object('user_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_timeouts(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: rustchat_application::ports::TimeoutQuery,
    ) -> Result<rustchat_application::ports::TimeoutPage, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        use rustchat_application::ports::{CommunityTimeout, ReportCursor, TimeoutPage};
        let rows = sqlx::query("SELECT t.user_id,u.username,t.expires_at FROM community_timeouts t JOIN users u ON u.id=t.user_id WHERE t.community_id=$1 AND t.expires_at>$3 AND community_has_permission($2,t.community_id,16) AND ($4::int IS NULL OR t.expires_at <= $3 + $4 * interval '1 hour') AND strpos(lower(u.username),lower($5))>0 AND ($6::timestamptz IS NULL OR (t.expires_at,t.user_id)>($6,$7)) ORDER BY t.expires_at,t.user_id LIMIT $8")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(now).bind(query.within_hours).bind(&query.search).bind(query.after.map(|c| c.created_at)).bind(query.after.map(|c| c.id)).bind(i64::try_from(query.limit + 1).unwrap_or(101)).fetch_all(&self.pool).await.map_err(db_error)?;
        let more = rows.len() > query.limit;
        let timeouts = rows
            .iter()
            .take(query.limit)
            .map(|r| {
                Ok(CommunityTimeout {
                    user_id: r.try_get("user_id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                    expires_at: r.try_get("expires_at").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if more {
            timeouts.last().map(|timeout| ReportCursor {
                created_at: timeout.expires_at,
                id: timeout.user_id,
            })
        } else {
            None
        };
        Ok(TimeoutPage {
            timeouts,
            next_cursor,
        })
    }

    async fn ban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
        expires_at: Option<OffsetDateTime>,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        // Keep role positions and existing assignments stable during the authority check.
        sqlx::query("SELECT id FROM community_roles WHERE community_id=$1 ORDER BY id FOR SHARE")
            .bind(community.as_uuid())
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT user_id FROM community_members WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        sqlx::query("SELECT role_id FROM community_member_roles WHERE community_id=$1 AND user_id IN ($2,$3) ORDER BY user_id,role_id FOR UPDATE").bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        let rank: Option<i32> = sqlx::query_scalar("SELECT COALESCE(min(r.position) FILTER (WHERE NOT r.is_default),2147483647) FROM community_members m LEFT JOIN community_member_roles mr ON mr.community_id=m.community_id AND mr.user_id=m.user_id LEFT JOIN community_roles r ON r.id=mr.role_id WHERE m.community_id=$1 AND m.user_id=$2 GROUP BY m.user_id")
            .bind(community.as_uuid()).bind(member.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let rank = rank.ok_or(AppError::NotFound)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16) AND $1 <> $3 AND $3 <> $4 AND ($1=$4 OR COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$2 AND mr.user_id=$1 AND NOT r.is_default),2147483647) < $5)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(member.as_uuid()).bind(owner).bind(rank).fetch_one(&mut *tx).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_bans(community_id,user_id,created_by,created_at,expires_at,target_rank) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(community_id,user_id) DO UPDATE SET created_by=EXCLUDED.created_by,created_at=EXCLUDED.created_at,expires_at=EXCLUDED.expires_at,target_rank=EXCLUDED.target_rank")
            .bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(now).bind(expires_at).bind(rank).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM conversation_members cm USING community_channels ch WHERE ch.conversation_id=cm.conversation_id AND ch.community_id=$1 AND cm.user_id=$2").bind(community.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("DELETE FROM community_members WHERE community_id=$1 AND user_id=$2")
            .bind(community.as_uuid())
            .bind(member.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let details = serde_json::json!({"user_id":member.as_uuid(),"expires_at":expires_at.map(|v| v.to_string())});
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.banned',$4,$5)").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(details).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_bans(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: rustchat_application::ports::BanQuery,
    ) -> Result<rustchat_application::ports::BanPage, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        use rustchat_application::ports::{BanKind, BanPage, CommunityBan, ReportCursor};
        let kind = match query.kind {
            BanKind::All => "all",
            BanKind::Permanent => "permanent",
            BanKind::Temporary => "temporary",
        };
        let rows = sqlx::query("SELECT b.user_id,u.username,b.created_at,b.expires_at FROM community_bans b JOIN users u ON u.id=b.user_id WHERE b.community_id=$1 AND (b.expires_at IS NULL OR b.expires_at>$3) AND community_has_permission($2,b.community_id,16) AND ($4::text='all' OR ($4='permanent' AND b.expires_at IS NULL) OR ($4='temporary' AND b.expires_at IS NOT NULL)) AND strpos(lower(u.username),lower($5))>0 AND ($6::timestamptz IS NULL OR (b.created_at,b.user_id)>($6,$7)) ORDER BY b.created_at,b.user_id LIMIT $8")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(now).bind(kind).bind(&query.search).bind(query.after.map(|c| c.created_at)).bind(query.after.map(|c| c.id)).bind(i64::try_from(query.limit + 1).unwrap_or(101)).fetch_all(&self.pool).await.map_err(db_error)?;
        let more = rows.len() > query.limit;
        let bans = rows
            .iter()
            .take(query.limit)
            .map(|r| {
                Ok(CommunityBan {
                    user_id: r.try_get("user_id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                    created_at: r.try_get("created_at").map_err(db_error)?,
                    expires_at: r.try_get("expires_at").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if more {
            bans.last().map(|ban| ReportCursor {
                created_at: ban.created_at,
                id: ban.user_id,
            })
        } else {
            None
        };
        Ok(BanPage { bans, next_cursor })
    }

    async fn unban_member(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let owner: Uuid =
            sqlx::query_scalar("SELECT owner_id FROM communities WHERE id=$1 FOR UPDATE")
                .bind(community.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?
                .ok_or(AppError::NotFound)?;
        let result = sqlx::query("DELETE FROM community_bans b WHERE b.community_id=$1 AND b.user_id=$2 AND community_has_permission($3,$1,16) AND ($3=$4 OR (b.target_rank=2147483647 AND EXISTS (SELECT 1 FROM community_member_roles mr JOIN community_roles r ON r.id=mr.role_id WHERE mr.community_id=$1 AND mr.user_id=$3 AND NOT r.is_default)))")
            .bind(community.as_uuid()).bind(member.as_uuid()).bind(caller.as_uuid()).bind(owner).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'member.unbanned',jsonb_build_object('user_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(member.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
}
