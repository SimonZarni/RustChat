//! Friend and block relationships.

use async_trait::async_trait;
use rustchat_domain::identity::{UserId, Username};
use time::OffsetDateTime;

use crate::error::AppError;

#[derive(Debug, Clone, serde::Serialize)]
pub struct SocialUser {
    pub id: uuid::Uuid,
    pub username: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FriendRequest {
    pub id: uuid::Uuid,
    pub user: SocialUser,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[async_trait]
pub trait SocialRepository: Send + Sync {
    async fn requests(&self, user: UserId, incoming: bool) -> Result<Vec<FriendRequest>, AppError>;
    async fn friends(&self, user: UserId) -> Result<Vec<SocialUser>, AppError>;
    async fn blocks(&self, user: UserId) -> Result<Vec<SocialUser>, AppError>;
    async fn send_request(
        &self,
        sender: UserId,
        username: &Username,
    ) -> Result<(uuid::Uuid, UserId), AppError>;
    async fn accept_request(&self, user: UserId, request: uuid::Uuid) -> Result<(), AppError>;
    async fn reject_request(&self, user: UserId, request: uuid::Uuid) -> Result<(), AppError>;
    async fn cancel_request(&self, user: UserId, request: uuid::Uuid) -> Result<(), AppError>;
    async fn remove_friend(&self, user: UserId, friend: UserId) -> Result<(), AppError>;
    async fn block(&self, user: UserId, username: &Username) -> Result<(), AppError>;
    async fn unblock(&self, user: UserId, blocked: UserId) -> Result<(), AppError>;
}
