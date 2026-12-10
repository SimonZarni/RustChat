//! Password change and account removal.

use super::*;

impl AuthService {
    /// Change credentials after proving knowledge of the current password.
    /// The current browser remains signed in; every other session is revoked
    /// in the same database transaction as the password update.
    pub async fn change_password(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
        new_password: String,
    ) -> Result<(), AppError> {
        let now = self.clock.now();
        let ip_key = login_ip_key(client_ip);
        let user_key = login_user_key(auth.user.username.as_str());
        self.enforce(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;
        self.enforce(
            &user_key,
            self.config.rate_limits.login_failures_per_user,
            now,
        )
        .await?;
        self.limiter
            .record(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;

        let Some(current_password) = PlainPassword::from_login_input(current_password) else {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            return Err(AppError::InvalidCredentials);
        };
        let credentials = self
            .users
            .find_credentials(&auth.user.username)
            .await?
            .ok_or(AppError::Unauthenticated)?;
        if !self
            .hasher
            .verify(current_password, credentials.password_hash)
            .await?
        {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            return Err(AppError::InvalidCredentials);
        }

        let new_password = PlainPassword::parse_new(new_password)?;
        let password_hash = self.hasher.hash(new_password).await?;
        self.sessions
            .update_password_and_revoke_other_sessions(
                auth.user.id,
                auth.session_id,
                password_hash,
                self.clock.now(),
            )
            .await?;
        self.limiter.reset(&user_key).await?;
        Ok(())
    }

    pub async fn deactivate_account(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
    ) -> Result<(), AppError> {
        self.verify_current_password(auth, client_ip, current_password)
            .await?;
        self.users
            .deactivate_account(auth.user.id, self.clock.now())
            .await
    }

    pub async fn delete_account(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
    ) -> Result<(), AppError> {
        self.verify_current_password(auth, client_ip, current_password)
            .await?;
        let opaque_secret = format!("deleted-{}", self.tokens.generate().raw);
        let unusable_password_hash = self
            .hasher
            .hash(PlainPassword::parse_new(opaque_secret)?)
            .await?;
        let compact_id = auth.user.id.as_uuid().simple().to_string();
        let tombstone_username = Username::parse(&format!("deleted_{}", &compact_id[..24]))?;
        self.users
            .delete_account(
                auth.user.id,
                &tombstone_username,
                &unusable_password_hash,
                self.clock.now(),
            )
            .await
    }

    pub(super) async fn verify_current_password(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        raw: String,
    ) -> Result<(), AppError> {
        let now = self.clock.now();
        let ip_key = login_ip_key(client_ip);
        let user_key = login_user_key(auth.user.username.as_str());
        self.enforce(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;
        self.enforce(
            &user_key,
            self.config.rate_limits.login_failures_per_user,
            now,
        )
        .await?;
        self.limiter
            .record(&ip_key, self.config.rate_limits.login_per_ip, now)
            .await?;
        let Some(password) = PlainPassword::from_login_input(raw) else {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            return Err(AppError::InvalidCredentials);
        };
        let credentials = self
            .users
            .find_credentials(&auth.user.username)
            .await?
            .ok_or(AppError::Unauthenticated)?;
        if self
            .hasher
            .verify(password, credentials.password_hash)
            .await?
        {
            self.limiter.reset(&user_key).await?;
            Ok(())
        } else {
            self.limiter
                .record(
                    &user_key,
                    self.config.rate_limits.login_failures_per_user,
                    now,
                )
                .await?;
            Err(AppError::InvalidCredentials)
        }
    }
}
