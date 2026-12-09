//! Identity concepts: users, sessions and the rules for their inputs.

use std::fmt;
use time::OffsetDateTime;
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a new time-ordered (UUIDv7) identifier.
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }

            pub fn from_uuid(value: Uuid) -> Self {
                Self(value)
            }

            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }
    };
}

id_type!(UserId);
id_type!(SessionId);
id_type!(ConversationId);
id_type!(MessageId);
id_type!(CommunityId);
id_type!(ChannelId);
id_type!(CategoryId);
id_type!(RoleId);
id_type!(InviteId);
id_type!(AuditEventId);
id_type!(AttachmentId);
id_type!(WebhookId);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EmailAddressError {
    #[error("email address is not valid")]
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmailAddress(String);

impl EmailAddress {
    pub fn parse(raw: &str) -> Result<Self, EmailAddressError> {
        let value = raw.trim().to_lowercase();
        if value.len() > 254 || value.is_empty() || value.chars().any(char::is_whitespace) {
            return Err(EmailAddressError::Invalid);
        }
        let Some((local, domain)) = value.split_once('@') else {
            return Err(EmailAddressError::Invalid);
        };
        if local.is_empty()
            || local.len() > 64
            || domain.is_empty()
            || domain.starts_with('.')
            || domain.ends_with('.')
            || !domain.contains('.')
            || value.matches('@').count() != 1
            || value.contains(['<', '>', ',', ';', ':', '"', '\\'])
        {
            return Err(EmailAddressError::Invalid);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub const USERNAME_MIN_LEN: usize = 3;
pub const USERNAME_MAX_LEN: usize = 32;
pub const PASSWORD_MIN_LEN: usize = 12;
pub const PASSWORD_MAX_LEN: usize = 128;

/// A normalized (lower-case ASCII) username: `[a-z0-9_]`, 3 to 32 characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Username(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UsernameError {
    #[error("username must be at least {USERNAME_MIN_LEN} characters")]
    TooShort,
    #[error("username must be at most {USERNAME_MAX_LEN} characters")]
    TooLong,
    #[error("username may only contain letters, digits and underscores")]
    InvalidCharacter,
}

impl Username {
    /// Validate and normalize a username. Matching is case-insensitive.
    pub fn parse(raw: &str) -> Result<Self, UsernameError> {
        let len = raw.chars().count();
        if len < USERNAME_MIN_LEN {
            return Err(UsernameError::TooShort);
        }
        if len > USERNAME_MAX_LEN {
            return Err(UsernameError::TooLong);
        }
        let normalized = raw.to_ascii_lowercase();
        if !normalized
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(UsernameError::InvalidCharacter);
        }
        Ok(Self(normalized))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Username {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A plaintext password. Never logged: `Debug` is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct PlainPassword(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PasswordError {
    #[error("password must be at least {PASSWORD_MIN_LEN} characters")]
    TooShort,
    #[error("password must be at most {PASSWORD_MAX_LEN} characters")]
    TooLong,
}

impl PlainPassword {
    /// Apply the password policy for a new password.
    pub fn parse_new(raw: String) -> Result<Self, PasswordError> {
        let len = raw.chars().count();
        if len < PASSWORD_MIN_LEN {
            return Err(PasswordError::TooShort);
        }
        if len > PASSWORD_MAX_LEN {
            return Err(PasswordError::TooLong);
        }
        Ok(Self(raw))
    }

    /// Accept a password supplied at login. Only bounds the length so that
    /// verification work stays bounded; the policy is not re-applied, so
    /// the result does not reveal whether an account exists.
    pub fn from_login_input(raw: String) -> Option<Self> {
        if raw.is_empty() || raw.chars().count() > PASSWORD_MAX_LEN {
            None
        } else {
            Some(Self(raw))
        }
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PlainPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PlainPassword(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub username: Username,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub user_id: UserId,
    pub username: Username,
    pub display_name: String,
    pub bio: String,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileVisibility {
    Everyone,
    ConversationMembers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfilePrivacy {
    pub discoverable: bool,
    pub visibility: ProfileVisibility,
    pub presence_visible: bool,
}

impl Default for ProfilePrivacy {
    fn default() -> Self {
        Self {
            discoverable: true,
            visibility: ProfileVisibility::Everyone,
            presence_visible: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    pub user_id: UserId,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

impl Session {
    pub fn is_expired_at(&self, now: OffsetDateTime) -> bool {
        now >= self.expires_at
    }
}

#[cfg(test)]
mod tests;
