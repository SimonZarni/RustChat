//! Friend and block relationships.

use async_trait::async_trait;
use rustchat_application::{
    error::AppError,
    ports::{FriendRequest, SocialRepository, SocialUser},
};
use rustchat_domain::identity::{UserId, Username};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::db_error;

pub struct PgSocialRepository {
    pool: PgPool,
}
impl PgSocialRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SocialRepository for PgSocialRepository {
    async fn requests(&self, user: UserId, incoming: bool) -> Result<Vec<FriendRequest>, AppError> {
        let (owner, peer) = if incoming {
            ("recipient_id", "sender_id")
        } else {
            ("sender_id", "recipient_id")
        };
        let sql = format!(
            "SELECT r.id,r.created_at,u.id AS user_id,u.username FROM friend_requests r JOIN users u ON u.id=r.{peer} WHERE r.{owner}=$1 AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL ORDER BY r.created_at DESC,r.id DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(user.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(FriendRequest {
                    id: r.try_get("id").map_err(db_error)?,
                    user: SocialUser {
                        id: r.try_get("user_id").map_err(db_error)?,
                        username: r.try_get("username").map_err(db_error)?,
                    },
                    created_at: r.try_get("created_at").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn friends(&self, user: UserId) -> Result<Vec<SocialUser>, AppError> {
        let rows=sqlx::query("SELECT u.id,u.username FROM friendships f JOIN users u ON u.id=CASE WHEN f.user_low=$1 THEN f.user_high ELSE f.user_low END WHERE (f.user_low=$1 OR f.user_high=$1) AND u.deleted_at IS NULL ORDER BY u.username").bind(user.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(SocialUser {
                    id: r.try_get("id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn blocks(&self, user: UserId) -> Result<Vec<SocialUser>, AppError> {
        let rows=sqlx::query("SELECT u.id,u.username FROM user_blocks b JOIN users u ON u.id=b.blocked_id WHERE b.blocker_id=$1 AND u.deleted_at IS NULL ORDER BY u.username").bind(user.as_uuid()).fetch_all(&self.pool).await.map_err(db_error)?;
        rows.into_iter()
            .map(|r| {
                Ok(SocialUser {
                    id: r.try_get("id").map_err(db_error)?,
                    username: r.try_get("username").map_err(db_error)?,
                })
            })
            .collect()
    }
    async fn send_request(
        &self,
        sender: UserId,
        username: &Username,
    ) -> Result<(Uuid, UserId), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let target:Uuid=sqlx::query_scalar("SELECT u.id FROM users u JOIN user_profiles p ON p.user_id=u.id WHERE u.username=$1 AND u.deleted_at IS NULL AND u.deactivated_at IS NULL AND u.suspended_at IS NULL AND (p.discoverable OR EXISTS(SELECT 1 FROM conversation_members mine JOIN conversation_members theirs ON theirs.conversation_id=mine.conversation_id WHERE mine.user_id=$2 AND theirs.user_id=u.id))")
            .bind(username.as_str()).bind(sender.as_uuid()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        if target == sender.as_uuid() {
            return Err(AppError::InvalidConversationRequest);
        }
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_blocks WHERE (blocker_id=$1 AND blocked_id=$2) OR (blocker_id=$2 AND blocked_id=$1))").bind(sender.as_uuid()).bind(target).fetch_one(&mut *tx).await.map_err(db_error)?;
        if blocked {
            return Err(AppError::NotFound);
        }
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM friendships WHERE user_low=LEAST($1,$2) AND user_high=GREATEST($1,$2)) OR EXISTS(SELECT 1 FROM friend_requests WHERE (sender_id=$1 AND recipient_id=$2) OR (sender_id=$2 AND recipient_id=$1))").bind(sender.as_uuid()).bind(target).fetch_one(&mut *tx).await.map_err(db_error)?;
        if exists {
            return Err(AppError::SocialConflict);
        }
        let id = sqlx::query_scalar(
            "INSERT INTO friend_requests(sender_id,recipient_id) VALUES($1,$2) RETURNING id",
        )
        .bind(sender.as_uuid())
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("INSERT INTO notifications(id,recipient_id,actor_id,kind,source_id,created_at) VALUES($1,$2,$3,'friend_request',$4,now()) ON CONFLICT DO NOTHING")
            .bind(Uuid::now_v7()).bind(target).bind(sender.as_uuid()).bind(id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok((id, UserId::from_uuid(target)))
    }
    async fn accept_request(&self, user: UserId, request: Uuid) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let sender: Uuid = sqlx::query_scalar(
            "DELETE FROM friend_requests WHERE id=$1 AND recipient_id=$2 RETURNING sender_id",
        )
        .bind(request)
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
        sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE recipient_id=$1 AND kind='friend_request' AND source_id=$2")
            .bind(user.as_uuid()).bind(request).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO friendships(user_low,user_high) VALUES(LEAST($1,$2),GREATEST($1,$2)) ON CONFLICT DO NOTHING").bind(user.as_uuid()).bind(sender).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn reject_request(&self, user: UserId, id: Uuid) -> Result<(), AppError> {
        self.remove_request(user, id, true).await
    }
    async fn cancel_request(&self, user: UserId, id: Uuid) -> Result<(), AppError> {
        self.remove_request(user, id, false).await
    }
    async fn remove_friend(&self, user: UserId, friend: UserId) -> Result<(), AppError> {
        let r = sqlx::query(
            "DELETE FROM friendships WHERE user_low=LEAST($1,$2) AND user_high=GREATEST($1,$2)",
        )
        .bind(user.as_uuid())
        .bind(friend.as_uuid())
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }
    async fn block(&self, user: UserId, username: &Username) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let target:Uuid=sqlx::query_scalar("SELECT id FROM users WHERE username=$1 AND deleted_at IS NULL AND deactivated_at IS NULL AND suspended_at IS NULL").bind(username.as_str()).fetch_optional(&mut *tx).await.map_err(db_error)?.ok_or(AppError::NotFound)?;
        if target == user.as_uuid() {
            return Err(AppError::InvalidConversationRequest);
        }
        sqlx::query(
            "INSERT INTO user_blocks(blocker_id,blocked_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
        )
        .bind(user.as_uuid())
        .bind(target)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            "DELETE FROM friendships WHERE user_low=LEAST($1,$2) AND user_high=GREATEST($1,$2)",
        )
        .bind(user.as_uuid())
        .bind(target)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("DELETE FROM friend_requests WHERE (sender_id=$1 AND recipient_id=$2) OR (sender_id=$2 AND recipient_id=$1)").bind(user.as_uuid()).bind(target).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE (recipient_id=$1 AND actor_id=$2) OR (recipient_id=$2 AND actor_id=$1)")
            .bind(user.as_uuid()).bind(target).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
    async fn unblock(&self, user: UserId, blocked: UserId) -> Result<(), AppError> {
        let r = sqlx::query("DELETE FROM user_blocks WHERE blocker_id=$1 AND blocked_id=$2")
            .bind(user.as_uuid())
            .bind(blocked.as_uuid())
            .execute(&self.pool)
            .await
            .map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }
}
impl PgSocialRepository {
    async fn remove_request(&self, user: UserId, id: Uuid, incoming: bool) -> Result<(), AppError> {
        let owner = if incoming {
            "recipient_id"
        } else {
            "sender_id"
        };
        let sql = format!("DELETE FROM friend_requests WHERE id=$1 AND {owner}=$2");
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let r = sqlx::query(&sql)
            .bind(id)
            .bind(user.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        if r.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE notifications SET read_at=COALESCE(read_at,now()) WHERE kind='friend_request' AND source_id=$1")
            .bind(id).execute(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
}
