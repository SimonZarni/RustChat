//! Channels, categories and slow mode.

use async_trait::async_trait;
use rustchat_application::error::AppError;
use rustchat_domain::{
    community::{Category, Channel, ChannelType},
    identity::{CategoryId, ChannelId, CommunityId, ConversationId, UserId},
};
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::postgres::db_error;
use rustchat_application::ports::CommunityChannels;

use super::{PgCommunityRepository, category_from, channel_from};

#[async_trait]
impl CommunityChannels for PgCommunityRepository {
    async fn get_slow_mode(
        &self,
        caller: UserId,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<i32, AppError> {
        sqlx::query_scalar("SELECT slow_mode_seconds FROM community_channels WHERE id=$1 AND community_id=$2 AND channel_type IN ('text','forum') AND community_has_permission($3,$2,4)")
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
        let changed = sqlx::query("UPDATE community_channels SET slow_mode_seconds=$4 WHERE id=$1 AND community_id=$2 AND channel_type IN ('text','forum') AND community_has_permission($3,$2,4)")
            .bind(channel.as_uuid()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(seconds).execute(&mut *tx).await.map_err(db_error)?;
        if changed.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("INSERT INTO community_audit_log(id,community_id,actor_id,event_type,details,created_at) VALUES($1,$2,$3,'channel.slow_mode_updated',jsonb_build_object('channel_id',$4::uuid,'seconds',$5::integer),now())")
            .bind(Uuid::now_v7()).bind(community.as_uuid()).bind(caller.as_uuid()).bind(channel.as_uuid()).bind(seconds).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(())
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

    async fn voice_permissions(
        &self,
        caller: UserId,
        channel: ChannelId,
    ) -> Result<Option<u64>, AppError> {
        let permissions: Option<i64> = sqlx::query_scalar("SELECT channel_permissions($2, ch.id) & ~(CASE WHEN EXISTS (SELECT 1 FROM voice_video_restrictions v WHERE v.channel_id = ch.id AND v.user_id = $2) THEN 3072 ELSE 0 END)::bigint FROM community_channels ch WHERE ch.id = $1 AND ch.channel_type = 'voice' AND channel_has_permission($2, ch.id, 513)")
            .bind(channel.as_uuid()).bind(caller.as_uuid()).fetch_optional(&self.pool).await.map_err(db_error)?;
        permissions
            .map(|bits| u64::try_from(bits).map_err(AppError::internal))
            .transpose()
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
}
