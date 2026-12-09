//! Communities, channels, roles and moderation.

use crate::moderation;
use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{AuditPage, CommunityRepository, TokenDigest, Webhook},
};
use rustchat_domain::{
    community::{Category, Channel, ChannelType, Community, Role},
    identity::{
        CategoryId, ChannelId, CommunityId, ConversationId, MessageId, RoleId, User, UserId,
        WebhookId,
    },
    message::{Message, MessageContent},
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgRow};
use time::OffsetDateTime;
use uuid::Uuid;

use super::messages::{insert_mentions, resolve_mentions};
use super::{
    db_error,
    rows::{audit_page, user_from},
};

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
        channel_type: if channel_type == "voice" {
            ChannelType::Voice
        } else {
            ChannelType::Text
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

#[async_trait]
impl CommunityRepository for PgCommunityRepository {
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
    async fn get_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<rustchat_application::ports::SpamSettings, AppError> {
        let row = sqlx::query("SELECT spam_message_limit,spam_new_member_limit,spam_new_member_hours,spam_mention_limit,spam_duplicate_limit FROM communities WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        Ok(rustchat_application::ports::SpamSettings {
            message_limit: row.try_get("spam_message_limit").map_err(db_error)?,
            new_member_limit: row.try_get("spam_new_member_limit").map_err(db_error)?,
            new_member_hours: row.try_get("spam_new_member_hours").map_err(db_error)?,
            mention_limit: row.try_get("spam_mention_limit").map_err(db_error)?,
            duplicate_limit: row.try_get("spam_duplicate_limit").map_err(db_error)?,
        })
    }
    async fn set_spam_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: rustchat_application::ports::SpamSettings,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let result = sqlx::query("UPDATE communities SET spam_message_limit=$3,spam_new_member_limit=$4,spam_new_member_hours=$5,spam_mention_limit=$6,spam_duplicate_limit=$7 WHERE id=$1 AND community_has_permission($2,id,2)").bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.message_limit).bind(settings.new_member_limit).bind(settings.new_member_hours).bind(settings.mention_limit).bind(settings.duplicate_limit).execute(&mut *tx).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'spam.settings_updated',jsonb_build_object('message_limit',$4::int,'new_member_limit',$5::int,'new_member_hours',$6::int,'mention_limit',$7::int,'duplicate_limit',$8::int),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(settings.message_limit).bind(settings.new_member_limit).bind(settings.new_member_hours).bind(settings.mention_limit).bind(settings.duplicate_limit).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError> {
        sqlx::query_scalar("SELECT slow_mode_seconds FROM community_channels WHERE id=$1 AND community_id=$2 AND channel_type='text' AND community_has_permission($3,$2,4)")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?.ok_or(AppError::NotFound)
    }

    async fn set_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        seconds: i32,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let changed = sqlx::query("UPDATE community_channels SET slow_mode_seconds=$4 WHERE id=$1 AND community_id=$2 AND channel_type='text' AND community_has_permission($3,$2,4)")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(seconds).execute(&mut *tx).await.map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'channel.slow_mode_updated',jsonb_build_object('channel_id',$4::uuid,'seconds',$5::integer),now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(channel.as_uuid()).bind(seconds).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }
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
    async fn create_report(
        &self,
        caller: UserId,
        community: CommunityId,
        target_user: Option<UserId>,
        target_message: Option<MessageId>,
        reason: &str,
    ) -> Result<(), AppError> {
        let result = sqlx::query("INSERT INTO community_reports (id, community_id, reporter_id, target_user_id, target_message_id, target_kind, reason, evidence_channel_id, evidence_content) SELECT $1,$2,$3,$4,$5,CASE WHEN $4::uuid IS NULL THEN 'message' ELSE 'user' END,$6,(SELECT c.id FROM messages m JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE m.id=$5 AND c.community_id=$2 AND channel_has_permission($3,c.id,129)),(SELECT m.content FROM messages m JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE m.id=$5 AND c.community_id=$2 AND m.deleted_at IS NULL AND channel_has_permission($3,c.id,129)) WHERE EXISTS (SELECT 1 FROM community_members WHERE community_id=$2 AND user_id=$3) AND (($4::uuid IS NOT NULL AND EXISTS (SELECT 1 FROM community_members WHERE community_id=$2 AND user_id=$4)) OR ($5::uuid IS NOT NULL AND EXISTS (SELECT 1 FROM messages m JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE m.id=$5 AND c.community_id=$2 AND channel_has_permission($3,c.id,129))))")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(target_user.map(|v| v.as_uuid())).bind(target_message.map(|v| v.as_uuid())).bind(reason).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    async fn moderation_history(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        query: rustchat_application::ports::ModerationHistoryQuery,
    ) -> Result<rustchat_application::ports::ModerationHistoryPage, AppError> {
        moderation::history(&self.pool, caller, community, member, query).await
    }

    async fn search_moderation_subjects(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        query: rustchat_application::ports::ModerationSubjectQuery,
    ) -> Result<rustchat_application::ports::ModerationSubjectPage, AppError> {
        moderation::search_subjects(&self.pool, caller, community, now, query).await
    }

    async fn repeat_offenders(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
        since: OffsetDateTime,
        before: Option<rustchat_application::ports::ReportCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::RepeatOffenderPage, AppError> {
        moderation::repeat_offenders(&self.pool, caller, community, now, since, before, limit).await
    }

    async fn get_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<rustchat_application::ports::EscalationSettings, AppError> {
        moderation::escalation_settings(&self.pool, caller, community).await
    }

    async fn set_escalation_settings(
        &self,
        caller: UserId,
        community: CommunityId,
        settings: rustchat_application::ports::EscalationSettings,
    ) -> Result<(), AppError> {
        moderation::set_escalation_settings(&self.pool, caller, community, settings).await
    }

    async fn escalation_suggestions(
        &self,
        caller: UserId,
        community: CommunityId,
        now: OffsetDateTime,
    ) -> Result<rustchat_application::ports::EscalationSuggestions, AppError> {
        moderation::escalation_suggestions(&self.pool, caller, community, now).await
    }

    async fn dismiss_escalation_suggestion(
        &self,
        caller: UserId,
        community: CommunityId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        moderation::dismiss_suggestion(&self.pool, caller, community, member, now).await
    }

    async fn list_member_notes(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        before: Option<rustchat_application::ports::ReportCursor>,
        limit: usize,
    ) -> Result<rustchat_application::ports::MemberNotePage, AppError> {
        moderation::list_notes(&self.pool, caller, community, subject, before, limit).await
    }

    async fn add_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: Uuid,
        body: &str,
    ) -> Result<(), AppError> {
        moderation::add_note(&self.pool, caller, community, subject, note, body).await
    }

    async fn delete_member_note(
        &self,
        caller: UserId,
        community: CommunityId,
        subject: UserId,
        note: Uuid,
    ) -> Result<(), AppError> {
        moderation::delete_note(&self.pool, caller, community, subject, note).await
    }

    async fn list_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        query: rustchat_application::ports::ReportQuery,
    ) -> Result<rustchat_application::ports::ReportPage, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1,$2,16)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        use rustchat_application::ports::{ReportCursor, ReportKind, ReportPage, ReportStatus};
        let status = match query.status {
            ReportStatus::Open => "open",
            ReportStatus::Resolved => "resolved",
            ReportStatus::All => "all",
        };
        let kind = query.kind.map(|kind| match kind {
            ReportKind::User => "user",
            ReportKind::Message => "message",
        });
        let rows = sqlx::query("SELECT r.id, r.reporter_id, r.target_user_id, r.target_message_id, r.target_kind, r.reason, r.created_at, r.resolved_at, r.resolved_by, r.resolution, u.username AS target_username, CASE WHEN channel_has_permission($2,c.id,129) THEN c.name END AS channel_name, CASE WHEN channel_has_permission($2,c.id,129) AND m.deleted_at IS NULL THEN m.content END AS message_content, CASE WHEN r.created_at >= now() - interval '90 days' AND channel_has_permission($2,r.evidence_channel_id,129) THEN r.evidence_content END AS evidence_content FROM community_reports r LEFT JOIN users u ON u.id=r.target_user_id LEFT JOIN messages m ON m.id=r.target_message_id LEFT JOIN community_channels c ON c.conversation_id=m.conversation_id WHERE r.community_id=$1 AND community_has_permission($2,r.community_id,16) AND ($3::text='all' OR ($3='open' AND r.resolved_at IS NULL) OR ($3='resolved' AND r.resolved_at IS NOT NULL)) AND ($4::text IS NULL OR r.target_kind=$4) AND ($5::timestamptz IS NULL OR (r.created_at,r.id)>($5,$6)) ORDER BY r.created_at,r.id LIMIT $7")
            .bind(community.as_uuid()).bind(caller.as_uuid()).bind(status).bind(kind).bind(query.after.map(|cursor| cursor.created_at)).bind(query.after.map(|cursor| cursor.id)).bind(i64::try_from(query.limit.saturating_add(1)).unwrap_or(i64::MAX)).fetch_all(&self.pool).await.map_err(db_error)?;
        let has_more = rows.len() > query.limit;
        let reports = rows
            .iter()
            .take(query.limit)
            .map(|r| {
                Ok(rustchat_application::ports::CommunityReport {
                    id: r.try_get("id").map_err(db_error)?,
                    reporter_id: r.try_get("reporter_id").map_err(db_error)?,
                    target_user_id: r.try_get("target_user_id").map_err(db_error)?,
                    target_message_id: r.try_get("target_message_id").map_err(db_error)?,
                    target_kind: r.try_get("target_kind").map_err(db_error)?,
                    target_username: r.try_get("target_username").map_err(db_error)?,
                    channel_name: r.try_get("channel_name").map_err(db_error)?,
                    message_content: r.try_get("message_content").map_err(db_error)?,
                    evidence_content: r.try_get("evidence_content").map_err(db_error)?,
                    reason: r.try_get("reason").map_err(db_error)?,
                    created_at: r.try_get("created_at").map_err(db_error)?,
                    resolved_at: r.try_get("resolved_at").map_err(db_error)?,
                    resolved_by: r.try_get("resolved_by").map_err(db_error)?,
                    resolution: r.try_get("resolution").map_err(db_error)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let next_cursor = if has_more {
            reports.last().map(|report| ReportCursor {
                created_at: report.created_at,
                id: report.id,
            })
        } else {
            None
        };
        Ok(ReportPage {
            reports,
            next_cursor,
        })
    }

    async fn bulk_resolve_reports(
        &self,
        caller: UserId,
        community: CommunityId,
        reports: &[Uuid],
        resolution: &str,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        // Lock in a stable order so overlapping bulk actions do not deadlock.
        let found: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM community_reports WHERE community_id=$1 AND id=ANY($2) AND resolved_at IS NULL AND community_has_permission($3,$1,16) ORDER BY id FOR UPDATE")
            .bind(community.as_uuid()).bind(reports).bind(caller.as_uuid()).fetch_all(&mut *tx).await.map_err(db_error)?;
        if found.len() != reports.len() {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE community_reports SET resolved_at=now(),resolved_by=$1,resolution=$3 WHERE community_id=$2 AND id=ANY($4)")
            .bind(caller.as_uuid()).bind(community.as_uuid()).bind(resolution).bind(&found).execute(&mut *tx).await.map_err(db_error)?;
        for report in found {
            sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'report.resolved',jsonb_build_object('report_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(report).execute(&mut *tx).await.map_err(db_error)?;
        }
        tx.commit().await.map_err(db_error)
    }

    async fn resolve_report(
        &self,
        caller: UserId,
        community: CommunityId,
        report: Uuid,
        resolution: &str,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let updated = sqlx::query("UPDATE community_reports SET resolved_at=now(), resolved_by=$1, resolution=$4 WHERE id=$3 AND community_id=$2 AND resolved_at IS NULL AND community_has_permission($1,$2,16)").bind(caller.as_uuid()).bind(community.as_uuid()).bind(report).bind(resolution).execute(&mut *tx).await.map_err(db_error)?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'report.resolved',jsonb_build_object('report_id',$4::uuid),now())").bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(report).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn list_audit(
        &self,
        caller: UserId,
        community: CommunityId,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError> {
        // 2 = MANAGE_COMMUNITY. Hidden from anyone without it, like other management reads.
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 2)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query(
            "SELECT a.id, a.event_type, a.created_at, a.details, \
                    a.actor_id AS actor_user_id, actor.username AS actor_username, \
                    NULL::uuid AS target_user_id, NULL::text AS target_username \
             FROM community_audit_log a \
             LEFT JOIN users actor ON actor.id = a.actor_id \
             WHERE a.community_id = $2 \
               AND ($1::uuid IS NULL \
                    OR (a.created_at, a.id) < (SELECT created_at, id FROM community_audit_log WHERE id = $1)) \
             ORDER BY a.created_at DESC, a.id DESC \
             LIMIT $3",
        )
        .bind(before.map(|id| id.as_uuid()))
        .bind(community.as_uuid())
        .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        audit_page(&rows, limit)
    }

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

    async fn create_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        name: String,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let id = Uuid::now_v7();
        // Only a text channel of this community, and only for a manager.
        let created = sqlx::query("INSERT INTO channel_webhooks (id, community_id, channel_id, name, token_digest, created_by, created_at) SELECT $1, ch.community_id, ch.id, $4, $5, $3, $6 FROM community_channels ch WHERE ch.id = $2 AND ch.community_id = $7 AND ch.channel_type = 'text' AND community_has_permission($3, ch.community_id, 4)")
            .bind(id).bind(channel.as_uuid()).bind(caller.as_uuid()).bind(&name).bind(token_digest.0.to_vec()).bind(now).bind(community.as_uuid())
            .execute(&mut *tx).await.map_err(db_error)?;
        if created.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'webhook.created',$4,$5)")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"webhook_id":id,"channel_id":channel.as_uuid(),"name":name})).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Webhook {
            id: WebhookId::from_uuid(id),
            community_id: community,
            channel_id: channel,
            name,
            created_by: Some(caller),
            created_at: now,
            last_used_at: None,
        })
    }

    async fn list_webhooks(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<Vec<Webhook>, AppError> {
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.id = $1 AND ch.community_id = $2 AND community_has_permission($3, ch.community_id, 4))")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !allowed {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT id, name, created_by, created_at, last_used_at FROM channel_webhooks WHERE channel_id = $1 ORDER BY created_at, id")
            .bind(channel.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter()
            .map(|row| {
                Ok(Webhook {
                    id: WebhookId::from_uuid(row.try_get("id").map_err(db_error)?),
                    community_id: community,
                    channel_id: channel,
                    name: row.try_get("name").map_err(db_error)?,
                    created_by: row
                        .try_get::<Option<Uuid>, _>("created_by")
                        .map_err(db_error)?
                        .map(UserId::from_uuid),
                    created_at: row.try_get("created_at").map_err(db_error)?,
                    last_used_at: row.try_get("last_used_at").map_err(db_error)?,
                })
            })
            .collect()
    }

    async fn delete_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let removed = sqlx::query("DELETE FROM channel_webhooks w USING community_channels ch WHERE w.id = $1 AND w.channel_id = $2 AND ch.id = w.channel_id AND ch.community_id = $3 AND community_has_permission($4, ch.community_id, 4)")
            .bind(webhook.as_uuid()).bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid())
            .execute(&mut *tx).await.map_err(db_error)?;
        if removed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'webhook.deleted',$4,now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(serde_json::json!({"webhook_id":webhook.as_uuid(),"channel_id":channel.as_uuid()}))
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    async fn rotate_webhook(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
        webhook: WebhookId,
        token_digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<Webhook, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("UPDATE channel_webhooks w SET token_digest=$5 FROM community_channels ch WHERE w.id=$1 AND w.channel_id=$2 AND ch.id=w.channel_id AND ch.community_id=$3 AND community_has_permission($4,ch.community_id,4) RETURNING w.name,w.created_by,w.created_at,w.last_used_at")
            .bind(webhook.as_uuid()).bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(token_digest.0.to_vec()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'webhook.rotated',jsonb_build_object('webhook_id',$4::uuid,'channel_id',$5::uuid),$6)")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(webhook.as_uuid()).bind(channel.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        let result = Webhook {
            id: webhook,
            community_id: community,
            channel_id: channel,
            name: row.try_get("name").map_err(db_error)?,
            created_by: row
                .try_get::<Option<Uuid>, _>("created_by")
                .map_err(db_error)?
                .map(UserId::from_uuid),
            created_at: row.try_get("created_at").map_err(db_error)?,
            last_used_at: row.try_get("last_used_at").map_err(db_error)?,
        };
        tx.commit().await.map_err(db_error)?;
        Ok(result)
    }

    async fn verify_webhook(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
    ) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM channel_webhooks w JOIN community_channels ch ON ch.id = w.channel_id WHERE w.id = $1 AND w.token_digest = $2 AND ch.channel_type = 'text')")
            .bind(webhook.as_uuid())
            .bind(token_digest.0.to_vec())
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)
    }

    async fn post_webhook_message(
        &self,
        webhook: WebhookId,
        token_digest: TokenDigest,
        content: MessageContent,
        allowed_mentions: Vec<UserId>,
        now: OffsetDateTime,
    ) -> Result<Message, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let found = sqlx::query("SELECT w.name, ch.conversation_id, c.id AS community_id, c.spam_mention_limit, c.spam_duplicate_limit FROM channel_webhooks w JOIN community_channels ch ON ch.id = w.channel_id JOIN communities c ON c.id=ch.community_id WHERE w.id = $1 AND w.token_digest = $2 AND ch.channel_type = 'text' FOR UPDATE OF w")
            .bind(webhook.as_uuid()).bind(token_digest.0.to_vec()).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let Some(found) = found else {
            return Err(AppError::NotFound);
        };
        let name: String = found.try_get("name").map_err(db_error)?;
        let conversation =
            ConversationId::from_uuid(found.try_get("conversation_id").map_err(db_error)?);
        let allowed_ids: Vec<Uuid> = allowed_mentions.iter().map(UserId::as_uuid).collect();
        let parsed = if allowed_ids.is_empty() {
            Vec::new()
        } else {
            resolve_mentions(&mut tx, conversation, content.as_str()).await?
        };
        let parsed_ids: Vec<Uuid> = parsed
            .iter()
            .map(UserId::as_uuid)
            .filter(|id| allowed_ids.contains(id))
            .collect();
        let recipients: Vec<Uuid> = sqlx::query_scalar("SELECT cm.user_id FROM conversation_members cm JOIN community_channels ch ON ch.conversation_id=cm.conversation_id WHERE cm.conversation_id=$1 AND cm.user_id=ANY($2) AND channel_has_permission(cm.user_id,ch.id,129) ORDER BY cm.user_id")
            .bind(conversation.as_uuid()).bind(&parsed_ids).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mention_limit: i32 = found.try_get("spam_mention_limit").map_err(db_error)?;
        let duplicate_limit: i32 = found.try_get("spam_duplicate_limit").map_err(db_error)?;
        let normalized = content.as_str().trim().to_lowercase();
        let spam_hash: Vec<u8> = if normalized.is_empty() {
            Vec::new()
        } else {
            Sha256::digest(normalized.as_bytes()).to_vec()
        };
        let duplicates: i64 = if duplicate_limit > 0 && !spam_hash.is_empty() {
            sqlx::query_scalar("SELECT count(*) FROM messages WHERE webhook_id=$1 AND spam_content_hash=$2 AND created_at>clock_timestamp()-interval '1 minute'")
                .bind(webhook.as_uuid()).bind(&spam_hash).fetch_one(&mut *tx).await.map_err(db_error)?
        } else {
            0
        };
        let reason = if mention_limit > 0 && recipients.len() > mention_limit as usize {
            Some("too many mentions in one message")
        } else if duplicate_limit > 0 && duplicates >= i64::from(duplicate_limit) {
            Some("repeated message limit reached; try again later")
        } else {
            None
        };
        if let Some(reason) = reason {
            let community: Uuid = found.try_get("community_id").map_err(db_error)?;
            let updated=sqlx::query("UPDATE community_audit_log SET details=jsonb_set(jsonb_set(details,'{count}',to_jsonb(COALESCE((details->>'count')::bigint,1)+1)),'{last_blocked_at}',to_jsonb(clock_timestamp())) WHERE id=(SELECT id FROM community_audit_log WHERE community_id=$1 AND event_type='spam.webhook_blocked' AND details->>'webhook_id'=$2::uuid::text AND details->>'reason'=$3 AND created_at>clock_timestamp()-interval '1 minute' ORDER BY created_at DESC,id DESC LIMIT 1)")
                .bind(community).bind(webhook.as_uuid()).bind(reason).execute(&mut *tx).await.map_err(db_error)?;
            if updated.rows_affected() == 0 {
                sqlx::query("INSERT INTO community_audit_log(id,community_id,event_type,details,created_at) VALUES($1,$2,'spam.webhook_blocked',jsonb_build_object('webhook_id',$3::uuid,'conversation_id',$4::uuid,'reason',$5::text,'count',1,'last_blocked_at',clock_timestamp()),clock_timestamp())")
                    .bind(Uuid::now_v7()).bind(community).bind(webhook.as_uuid()).bind(conversation.as_uuid()).bind(reason).execute(&mut *tx).await.map_err(db_error)?;
            }
            tx.commit().await.map_err(db_error)?;
            return Err(AppError::SpamBlocked { reason });
        }
        let now = now
            .replace_nanosecond(now.nanosecond() / 1000 * 1000)
            .unwrap_or(now);
        let sequence: i64 = sqlx::query_scalar("UPDATE conversations SET last_sequence = last_sequence + 1, last_message_at = GREATEST(last_message_at, $2) WHERE id = $1 RETURNING last_sequence")
            .bind(conversation.as_uuid()).bind(now).fetch_one(&mut *tx).await.map_err(db_error)?;
        let id = MessageId::new();
        let client_message_id = Uuid::now_v7();
        let fingerprint: [u8; 32] = Sha256::digest(content.as_str().as_bytes()).into();
        sqlx::query("INSERT INTO messages (id, conversation_id, sequence, sender_id, webhook_id, webhook_name, client_message_id, content, request_fingerprint, created_at, spam_content_hash) VALUES ($1, $2, $3, NULL, $4, $5, $6, $7, $8, $9, $10)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(sequence).bind(webhook.as_uuid()).bind(&name).bind(client_message_id).bind(content.as_str()).bind(fingerprint.as_slice()).bind(now).bind(if spam_hash.is_empty() { None } else { Some(&spam_hash) })
            .execute(&mut *tx).await.map_err(db_error)?;
        let mentioned_user_ids: Vec<UserId> =
            recipients.iter().copied().map(UserId::from_uuid).collect();
        insert_mentions(&mut tx, id, conversation, &mentioned_user_ids).await?;
        for recipient in &recipients {
            sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,conversation_id,message_id,created_at) SELECT $1,$2,NULL,'mention',$3,$4,$3,$5 WHERE NOT EXISTS(SELECT 1 FROM conversation_notification_preferences p WHERE p.user_id=$2 AND p.conversation_id=$4 AND (p.muted OR (p.muted_until IS NOT NULL AND p.muted_until>now()) OR NOT p.mentions_enabled)) ON CONFLICT DO NOTHING")
                .bind(Uuid::now_v7()).bind(recipient).bind(id.as_uuid()).bind(conversation.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        }
        let payload = serde_json::json!({
            "type": "message.created",
            "version": 1,
            "event_id": id.as_uuid(),
            "conversation_id": conversation.as_uuid(),
            "sequence": sequence,
            "occurred_at": now.format(&time::format_description::well_known::Rfc3339).map_err(AppError::internal)?,
            "payload": { "message_id": id.as_uuid(), "sender_id": serde_json::Value::Null, "webhook_name": name, "client_message_id": client_message_id, "reply_to_message_id": serde_json::Value::Null, "mentioned_user_ids": recipients, "content": content.as_str() }
        });
        sqlx::query("INSERT INTO outbox_events (id, conversation_id, sequence, event_type, payload, created_at) VALUES ($1, $2, $3, 'message.created', $4, $5)")
            .bind(id.as_uuid()).bind(conversation.as_uuid()).bind(sequence).bind(payload).bind(now)
            .execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("UPDATE channel_webhooks SET last_used_at = $2 WHERE id = $1")
            .bind(webhook.as_uuid())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Message {
            id,
            conversation_id: conversation,
            sender_id: None,
            webhook_name: Some(name),
            sequence,
            client_message_id,
            reply_to_message_id: None,
            thread_root_id: None,
            also_in_channel: false,
            thread_reply_count: 0,
            thread_last_reply_at: None,
            mentioned_user_ids,
            content,
            created_at: now,
            edited_at: None,
            deleted_at: None,
        })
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

    async fn create_category(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
    ) -> Result<Category, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 4)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let position: i32 = sqlx::query_scalar("SELECT COALESCE(max(position) + 1, 0) FROM community_categories WHERE community_id = $1")
            .bind(community.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO community_categories (id, community_id, name, position) VALUES ($1, $2, $3, $4)")
            .bind(id).bind(community.as_uuid()).bind(name).bind(position).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Category {
            id: CategoryId::from_uuid(id),
            community_id: community,
            name: name.to_owned(),
            position,
        })
    }

    async fn list_categories(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Category>, AppError> {
        let permitted: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        let rows = sqlx::query("SELECT id, community_id, name, position FROM community_categories WHERE community_id = $1 ORDER BY position, id")
            .bind(community.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.iter().map(category_from).collect()
    }

    async fn update_category(
        &self,
        caller: UserId,
        category: CategoryId,
        name: &str,
        position: i32,
    ) -> Result<Category, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT community_id FROM community_categories WHERE id = $1 AND community_has_permission($2, community_id, 4) FOR UPDATE")
            .bind(category.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let community: Uuid = row.try_get("community_id").map_err(db_error)?;
        let rows = sqlx::query("SELECT id FROM community_categories WHERE community_id = $1 ORDER BY position, id FOR UPDATE")
            .bind(community).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut ids: Vec<Uuid> = rows
            .iter()
            .map(|row| row.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        let old = ids
            .iter()
            .position(|id| *id == category.as_uuid())
            .ok_or(AppError::NotFound)?;
        let moving = ids.remove(old);
        let index = usize::try_from(position)
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(index, moving);
        let offset = i32::try_from(ids.len() + 1).map_err(AppError::internal)?;
        sqlx::query(
            "UPDATE community_categories SET position = position + $2 WHERE community_id = $1",
        )
        .bind(community)
        .bind(offset)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        for (position, id) in ids.iter().enumerate() {
            sqlx::query("UPDATE community_categories SET position = $2 WHERE id = $1")
                .bind(id)
                .bind(i32::try_from(position).map_err(AppError::internal)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        sqlx::query("UPDATE community_categories SET name = $2 WHERE id = $1")
            .bind(category.as_uuid())
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let row = sqlx::query(
            "SELECT id, community_id, name, position FROM community_categories WHERE id = $1",
        )
        .bind(category.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        category_from(&row)
    }

    async fn delete_category(&self, caller: UserId, category: CategoryId) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM community_categories WHERE id = $1 AND community_has_permission($2, community_id, 4)")
            .bind(category.as_uuid()).bind(caller.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_channel(
        &self,
        caller: UserId,
        community: CommunityId,
        name: &str,
        description: &str,
        category: Option<CategoryId>,
        read_only: bool,
        channel_type: ChannelType,
        now: OffsetDateTime,
    ) -> Result<Channel, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let permitted: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 4)")
            .bind(caller.as_uuid())
            .bind(community.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !permitted {
            return Err(AppError::NotFound);
        }
        if let Some(category) = category {
            let belongs: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_categories WHERE id = $1 AND community_id = $2)")
                .bind(category.as_uuid()).bind(community.as_uuid()).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !belongs {
                return Err(AppError::NotFound);
            }
        }
        let position: i32 = sqlx::query_scalar(
            "SELECT COALESCE(max(position) + 1, 0) FROM community_channels WHERE community_id = $1",
        )
        .bind(community.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let conversation = Uuid::now_v7();
        sqlx::query("INSERT INTO conversations (id, kind, created_by, created_at) VALUES ($1, 'group', $2, $3)")
            .bind(conversation).bind(caller.as_uuid()).bind(now).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO conversation_members (conversation_id, user_id, joined_at) SELECT $1, user_id, $2 FROM community_members WHERE community_id = $3")
            .bind(conversation).bind(now).bind(community.as_uuid()).execute(&mut *tx).await.map_err(db_error)?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO community_channels (id, community_id, conversation_id, name, description, position, read_only, created_at, category_id, channel_type) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)")
            .bind(id).bind(community.as_uuid()).bind(conversation).bind(name).bind(description).bind(position).bind(read_only).bind(now).bind(category.map(|id| id.as_uuid())).bind(channel_type.as_str())
            .execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(Channel {
            id: ChannelId::from_uuid(id),
            community_id: community,
            conversation_id: ConversationId::from_uuid(conversation),
            category_id: category,
            channel_type,
            name: name.to_owned(),
            description: description.to_owned(),
            position,
            read_only,
            created_at: now,
        })
    }

    async fn list_channels(
        &self,
        caller: UserId,
        community: CommunityId,
    ) -> Result<Vec<Channel>, AppError> {
        let rows = sqlx::query("SELECT ch.id, ch.community_id, ch.conversation_id, ch.name, ch.description, ch.position, ch.read_only, ch.created_at, ch.category_id, ch.channel_type FROM community_channels ch WHERE ch.community_id = $1 AND channel_has_permission($2, ch.id, 129) ORDER BY COALESCE(ch.category_id, '00000000-0000-0000-0000-000000000000'::uuid), ch.position, ch.id")
            .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        if rows.is_empty() {
            let is_member: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_members WHERE community_id = $1 AND user_id = $2)")
                .bind(community.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)?;
            if !is_member {
                return Err(AppError::NotFound);
            }
        }
        rows.iter().map(channel_from).collect()
    }

    async fn can_join_voice(&self, caller: UserId, channel: ChannelId) -> Result<bool, AppError> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_channels ch WHERE ch.id = $1 AND ch.channel_type = 'voice' AND channel_has_permission($2, ch.id, 513))")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).fetch_one(&self.pool).await.map_err(db_error)
    }

    #[allow(clippy::too_many_arguments)]
    async fn update_channel(
        &self,
        caller: UserId,
        channel: ChannelId,
        name: &str,
        description: &str,
        category: Option<Option<CategoryId>>,
        read_only: bool,
        requested_position: i32,
    ) -> Result<Channel, AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let row = sqlx::query("SELECT community_id FROM community_channels WHERE id = $1 AND community_has_permission($2, community_id, 4) FOR UPDATE")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        let community: Uuid = row.try_get("community_id").map_err(db_error)?;
        if let Some(Some(category)) = category {
            let belongs: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM community_categories WHERE id = $1 AND community_id = $2)")
                .bind(category.as_uuid()).bind(community).fetch_one(&mut *tx).await.map_err(db_error)?;
            if !belongs {
                return Err(AppError::NotFound);
            }
        }
        let rows = sqlx::query("SELECT id FROM community_channels WHERE community_id = $1 ORDER BY position, id FOR UPDATE")
            .bind(community).fetch_all(&mut *tx).await.map_err(db_error)?;
        let mut ids: Vec<Uuid> = rows
            .iter()
            .map(|r| r.try_get("id").map_err(db_error))
            .collect::<Result<_, _>>()?;
        let old_index = ids
            .iter()
            .position(|id| *id == channel.as_uuid())
            .ok_or(AppError::NotFound)?;
        let id = ids.remove(old_index);
        let new_index = usize::try_from(requested_position)
            .unwrap_or(usize::MAX)
            .min(ids.len());
        ids.insert(new_index, id);
        sqlx::query(
            "UPDATE community_channels SET position = position + $2 WHERE community_id = $1",
        )
        .bind(community)
        .bind(i32::try_from(ids.len() + 1).map_err(AppError::internal)?)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        for (position, channel_id) in ids.iter().enumerate() {
            sqlx::query("UPDATE community_channels SET position = $2 WHERE id = $1")
                .bind(channel_id)
                .bind(i32::try_from(position).map_err(AppError::internal)?)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let updated = sqlx::query("UPDATE community_channels SET name = $2, description = $3, read_only = $4, category_id = CASE WHEN $6 THEN $5 ELSE category_id END WHERE id = $1 RETURNING id, community_id, conversation_id, name, description, position, read_only, created_at, category_id, channel_type")
            .bind(channel.as_uuid()).bind(name).bind(description).bind(read_only).bind(category.flatten().map(|id| id.as_uuid())).bind(category.is_some()).fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        channel_from(&updated)
    }

    async fn delete_channel(&self, caller: UserId, channel: ChannelId) -> Result<(), AppError> {
        let result = sqlx::query("DELETE FROM conversations WHERE id = (SELECT ch.conversation_id FROM community_channels ch WHERE ch.id = $1 AND community_has_permission($2, ch.community_id, 4))")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).execute(&self.pool).await.map_err(db_error)?;
        if result.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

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
