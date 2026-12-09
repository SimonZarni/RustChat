//! User accounts, credentials and email verification.

use async_trait::async_trait;
use rustchat_domain::identity::{
    EmailAddress, ProfilePrivacy, User, UserId, UserProfile, Username,
};
use time::OffsetDateTime;

use crate::error::AppError;

use super::{AuditPage, TokenDigest};

pub struct NewUser {
    pub id: UserId,
    pub username: Username,
    pub email: Option<EmailAddress>,
    pub password_hash: String,
    pub created_at: OffsetDateTime,
}

pub struct UserCredentials {
    pub user: User,
    pub password_hash: String,
}

/// The recovery email address of an account and whether its owner confirmed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailStatus {
    pub address: Option<EmailAddress>,
    pub verified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyEmailOutcome {
    Verified,
    /// Unknown, used, expired, or issued for an address the account no longer has.
    Invalid,
    /// Another account has already verified this address.
    AddressInUse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminUser {
    pub user: User,
    pub is_instance_admin: bool,
    pub deactivated_at: Option<OffsetDateTime>,
    pub suspended_at: Option<OffsetDateTime>,
    pub deleted_at: Option<OffsetDateTime>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CreateUserOutcome {
    Created,
    UsernameTaken,
    EmailTaken,
}

#[async_trait]
pub trait UserRepository: Send + Sync {
    async fn create(&self, user: NewUser) -> Result<CreateUserOutcome, AppError>;
    async fn find_credentials(
        &self,
        username: &Username,
    ) -> Result<Option<UserCredentials>, AppError>;
    async fn find_discoverable(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<User>, AppError>;
    async fn find_profile_for_caller(
        &self,
        caller: UserId,
        username: &Username,
    ) -> Result<Option<UserProfile>, AppError>;
    async fn update_username(&self, user_id: UserId, username: &Username)
    -> Result<User, AppError>;
    async fn get_profile(&self, user_id: UserId) -> Result<UserProfile, AppError>;
    async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
        now: OffsetDateTime,
    ) -> Result<UserProfile, AppError>;
    async fn get_privacy(&self, user_id: UserId) -> Result<ProfilePrivacy, AppError>;
    async fn update_privacy(
        &self,
        user_id: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError>;
    async fn deactivate_account(
        &self,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn delete_account(
        &self,
        user_id: UserId,
        tombstone_username: &Username,
        unusable_password_hash: &str,
        now: OffsetDateTime,
    ) -> Result<(), AppError>;
    async fn email_status(&self, user_id: UserId) -> Result<EmailStatus, AppError>;
    /// Set or clear the address. A new address is unverified, and verification
    /// tokens issued for the previous one are discarded.
    async fn set_email(
        &self,
        user_id: UserId,
        email: Option<&EmailAddress>,
    ) -> Result<(), AppError>;
    /// Store a verification token for the account's current address, replacing
    /// earlier ones. Returns false when the account no longer has `email`.
    async fn issue_email_verification_token(
        &self,
        user_id: UserId,
        email: &EmailAddress,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError>;
    /// Consume a verification token and mark its address verified.
    async fn verify_email_with_token(
        &self,
        digest: TokenDigest,
        now: OffsetDateTime,
    ) -> Result<VerifyEmailOutcome, AppError>;
    async fn issue_password_reset_token(
        &self,
        email: &EmailAddress,
        digest: TokenDigest,
        now: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<bool, AppError>;
    async fn reset_password_with_token(
        &self,
        digest: TokenDigest,
        password_hash: String,
        now: OffsetDateTime,
    ) -> Result<bool, AppError>;
    async fn list_admin_users(&self, limit: i64) -> Result<Vec<AdminUser>, AppError>;
    /// Instance administration audit events, newest first.
    async fn list_admin_audit(
        &self,
        before: Option<rustchat_domain::identity::AuditEventId>,
        limit: usize,
    ) -> Result<AuditPage, AppError>;
    async fn set_user_suspended(
        &self,
        actor: UserId,
        target: UserId,
        suspended: bool,
        now: OffsetDateTime,
    ) -> Result<AdminUser, AppError>;
}
