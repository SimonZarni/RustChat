//! Small cross-cutting services: hashing, tokens, email and the clock.

use async_trait::async_trait;
use rustchat_domain::identity::{EmailAddress, PlainPassword};
use time::OffsetDateTime;

use crate::error::AppError;

/// SHA-256 digest of a session token. Only digests are persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenDigest(pub [u8; 32]);

/// A freshly generated secret session token and its digest.
pub struct NewToken {
    pub raw: String,
    pub digest: TokenDigest,
}

#[async_trait]
pub trait PasswordHasher: Send + Sync {
    async fn hash(&self, password: PlainPassword) -> Result<String, AppError>;
    async fn verify(&self, password: PlainPassword, hash: String) -> Result<bool, AppError>;
    /// Spend the same effort as `verify` against a fixed dummy hash, so that
    /// login timing does not reveal whether an account exists.
    async fn verify_dummy(&self, password: PlainPassword) -> Result<(), AppError>;
}

pub trait TokenService: Send + Sync {
    fn generate(&self) -> NewToken;
    /// A human-typable single-use recovery code (about 80 bits), for example
    /// `k3m9-x2pq-7vhd-4tnw`.
    fn recovery_code(&self) -> String;
    fn digest(&self, raw: &str) -> TokenDigest;
}

#[async_trait]
pub trait EmailDelivery: Send + Sync {
    async fn send(
        &self,
        recipient: &EmailAddress,
        subject: &str,
        text: &str,
    ) -> Result<(), AppError>;
}

pub trait Clock: Send + Sync {
    fn now(&self) -> OffsetDateTime;
}
