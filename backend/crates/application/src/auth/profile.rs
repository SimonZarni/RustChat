//! Profiles and privacy.

use super::*;

impl AuthService {
    pub async fn profile(&self, user_id: UserId) -> Result<UserProfile, AppError> {
        self.users.get_profile(user_id).await
    }

    pub async fn user_profile(
        &self,
        caller: UserId,
        username: &str,
    ) -> Result<UserProfile, AppError> {
        let username = Username::parse(username)?;
        self.users
            .find_profile_for_caller(caller, &username)
            .await?
            .ok_or(AppError::NotFound)
    }

    pub async fn privacy(&self, user_id: UserId) -> Result<ProfilePrivacy, AppError> {
        self.users.get_privacy(user_id).await
    }

    pub async fn update_privacy(
        &self,
        user_id: UserId,
        privacy: ProfilePrivacy,
    ) -> Result<ProfilePrivacy, AppError> {
        self.users.update_privacy(user_id, privacy).await
    }

    pub async fn update_username(&self, user_id: UserId, username: &str) -> Result<User, AppError> {
        let username = Username::parse(username)?;
        self.users.update_username(user_id, &username).await
    }

    pub async fn update_profile(
        &self,
        user_id: UserId,
        display_name: &str,
        bio: &str,
    ) -> Result<UserProfile, AppError> {
        if display_name.chars().count() > 64 || bio.chars().count() > 280 {
            return Err(AppError::InvalidProfile);
        }
        self.users
            .update_profile(user_id, display_name.trim(), bio.trim(), self.clock.now())
            .await
    }
}
