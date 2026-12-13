//! Moderator blocks on video in voice channels.

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{CommunityVoiceModeration, RestrictedMember, VideoRestrictions},
};
use rustchat_domain::identity::{ChannelId, UserId};
use sqlx::{Postgres, Row, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;

use super::PgCommunityRepository;

/// The community of a voice channel the caller may join.
const JOINABLE_VOICE_CHANNEL: &str = "SELECT community_id FROM community_channels WHERE id = $1 AND channel_type = 'voice' AND channel_has_permission($2, id, 513)";

/// Manage members (16), over someone else who is not the owner and, unless the
/// caller owns the community, ranks below the caller.
const OUTRANKS: &str = "SELECT community_has_permission($1, c.id, 16) AND $1 <> $3 AND $3 <> c.owner_id \
    AND EXISTS (SELECT 1 FROM community_members m WHERE m.community_id = c.id AND m.user_id = $3) \
    AND ($1 = c.owner_id \
        OR COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id = mr.role_id WHERE mr.community_id = c.id AND mr.user_id = $1 AND NOT r.is_default), 2147483647) \
         < COALESCE((SELECT min(r.position) FROM community_member_roles mr JOIN community_roles r ON r.id = mr.role_id WHERE mr.community_id = c.id AND mr.user_id = $3 AND NOT r.is_default), 2147483647)) \
    FROM communities c WHERE c.id = $2";

/// Locks the community so ranks cannot change underneath, then checks them.
async fn authorize(
    tx: &mut Transaction<'_, Postgres>,
    caller: UserId,
    channel: ChannelId,
    member: UserId,
) -> Result<Uuid, AppError> {
    let community: Uuid = sqlx::query_scalar(JOINABLE_VOICE_CHANNEL)
        .bind(channel.as_uuid())
        .bind(caller.as_uuid())
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
    sqlx::query("SELECT id FROM communities WHERE id = $1 FOR UPDATE")
        .bind(community)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    let permitted: Option<bool> = sqlx::query_scalar(OUTRANKS)
        .bind(caller.as_uuid())
        .bind(community)
        .bind(member.as_uuid())
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?;
    if permitted != Some(true) {
        return Err(AppError::NotFound);
    }
    Ok(community)
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    community: Uuid,
    caller: UserId,
    event: &str,
    channel: ChannelId,
    member: UserId,
    now: OffsetDateTime,
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,$4,jsonb_build_object('user_id',$5::uuid,'channel_id',$6::uuid),$7)")
        .bind(Uuid::now_v7())
        .bind(community)
        .bind(caller.as_uuid())
        .bind(event)
        .bind(member.as_uuid())
        .bind(channel.as_uuid())
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

#[async_trait]
impl CommunityVoiceModeration for PgCommunityRepository {
    async fn restrict_video(
        &self,
        caller: UserId,
        channel: ChannelId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let community = authorize(&mut tx, caller, channel, member).await?;
        let added = sqlx::query("INSERT INTO voice_video_restrictions(channel_id,user_id,created_by,created_at) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
            .bind(channel.as_uuid())
            .bind(member.as_uuid())
            .bind(caller.as_uuid())
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        // A repeat (say, after the voice server was unreachable) is not a new action.
        if added.rows_affected() == 1 {
            audit(
                &mut tx,
                community,
                caller,
                "voice.video_restricted",
                channel,
                member,
                now,
            )
            .await?;
        }
        tx.commit().await.map_err(db_error)
    }

    async fn restore_video(
        &self,
        caller: UserId,
        channel: ChannelId,
        member: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let community = authorize(&mut tx, caller, channel, member).await?;
        let removed = sqlx::query(
            "DELETE FROM voice_video_restrictions WHERE channel_id = $1 AND user_id = $2",
        )
        .bind(channel.as_uuid())
        .bind(member.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if removed.rows_affected() == 1 {
            audit(
                &mut tx,
                community,
                caller,
                "voice.video_restored",
                channel,
                member,
                now,
            )
            .await?;
        }
        tx.commit().await.map_err(db_error)
    }

    async fn video_restrictions(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<VideoRestrictions, AppError> {
        let community: Uuid = sqlx::query_scalar(JOINABLE_VOICE_CHANNEL)
            .bind(channel.as_uuid())
            .bind(caller.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(db_error)?
            .ok_or(AppError::NotFound)?;
        let can_moderate: bool = sqlx::query_scalar("SELECT community_has_permission($1, $2, 16)")
            .bind(caller.as_uuid())
            .bind(community)
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        if !can_moderate {
            return Ok(VideoRestrictions {
                can_moderate,
                members: Vec::new(),
            });
        }
        let rows = sqlx::query("SELECT v.user_id, u.username FROM voice_video_restrictions v JOIN users u ON u.id = v.user_id WHERE v.channel_id = $1 ORDER BY u.username LIMIT 200")
            .bind(channel.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        let members = rows
            .iter()
            .map(|row| {
                Ok(RestrictedMember {
                    user_id: UserId::from_uuid(row.try_get("user_id").map_err(db_error)?),
                    username: row.try_get("username").map_err(db_error)?,
                })
            })
            .collect::<Result<_, AppError>>()?;
        Ok(VideoRestrictions {
            can_moderate,
            members,
        })
    }
}
