//! Email verification and password recovery.

use super::*;

impl AuthService {
    pub fn with_email_delivery(
        mut self,
        delivery: Arc<dyn EmailDelivery>,
        public_url: String,
    ) -> Self {
        self.email_delivery = Some(delivery);
        self.public_url = Some(public_url.trim_end_matches('/').to_owned());
        self
    }

    pub(super) fn email_delivery(&self) -> Result<(&dyn EmailDelivery, &str), AppError> {
        let delivery = self
            .email_delivery
            .as_deref()
            .ok_or(AppError::EmailUnavailable)?;
        let public_url = self
            .public_url
            .as_deref()
            .ok_or(AppError::EmailUnavailable)?;
        Ok((delivery, public_url))
    }

    pub async fn request_password_reset(
        &self,
        client_ip: IpAddr,
        raw_email: &str,
    ) -> Result<(), AppError> {
        let (delivery, public_url) = self.email_delivery()?;
        let now = self.clock.now();
        let ip_key = login_ip_key(client_ip).replace("login:", "recovery:");
        let ip_rule = self.config.rate_limits.login_per_ip;
        let email_rule = self.config.rate_limits.login_failures_per_user;
        self.enforce(&ip_key, ip_rule, now).await?;
        self.limiter.record(&ip_key, ip_rule, now).await?;

        let email = EmailAddress::parse(raw_email)?;
        let email_digest = self.tokens.digest(email.as_str());
        let email_key = format!("recovery:email:{:02x?}", email_digest.0);
        self.enforce(&email_key, email_rule, now).await?;
        self.limiter.record(&email_key, email_rule, now).await?;

        let token = self.tokens.generate();
        let raw = token.raw;
        let digest = token.digest;
        let expires_at = now + Duration::hours(1);
        if self
            .users
            .issue_password_reset_token(&email, digest, now, expires_at)
            .await?
        {
            let link = format!("{public_url}/reset-password?token={raw}");
            if delivery
                .send(
                    &email,
                    "Reset your RustChat password",
                    &format!("Reset your password by opening this link:\n\n{link}\n\nThis link expires in one hour. If you did not request it, you can ignore this message."),
                )
                .await
                .is_err()
            {
                tracing::warn!("password reset email delivery failed");
            }
        }
        Ok(())
    }

    /// The caller's recovery address and whether it is verified.
    pub async fn email_status(&self, user_id: UserId) -> Result<EmailStatus, AppError> {
        self.users.email_status(user_id).await
    }

    /// Set or clear the recovery address after re-checking the password. A new
    /// address starts unverified; a verification link is sent when email
    /// delivery is configured.
    pub async fn set_email(
        &self,
        auth: &AuthContext,
        client_ip: IpAddr,
        current_password: String,
        email: Option<&str>,
    ) -> Result<EmailStatus, AppError> {
        let email = email
            .filter(|value| !value.trim().is_empty())
            .map(EmailAddress::parse)
            .transpose()?;
        self.verify_current_password(auth, client_ip, current_password)
            .await?;
        self.users.set_email(auth.user.id, email.as_ref()).await?;
        if let (Some(email), true) = (email, self.email_delivery.is_some())
            && let Err(error) = self.send_email_verification(auth.user.id, &email).await
        {
            tracing::warn!(%error, "verification email could not be sent");
        }
        self.users.email_status(auth.user.id).await
    }

    /// Send a fresh verification link to the caller's unverified address.
    /// Does nothing when there is no address or it is already verified.
    pub async fn resend_email_verification(&self, auth: &AuthContext) -> Result<(), AppError> {
        self.email_delivery()?;
        let now = self.clock.now();
        let rule = RateLimitRule {
            max: EMAIL_VERIFICATION_SENDS_PER_HOUR,
            window: Duration::hours(1),
        };
        let key = format!("email-verify:user:{}", auth.user.id.as_uuid());
        self.enforce(&key, rule, now).await?;
        self.limiter.record(&key, rule, now).await?;
        let status = self.users.email_status(auth.user.id).await?;
        match status.address {
            Some(address) if !status.verified => {
                self.send_email_verification(auth.user.id, &address).await
            }
            _ => Ok(()),
        }
    }

    /// Confirm an address from the emailed link. The link is single-use and
    /// works from any browser, so it does not require a session.
    pub async fn verify_email(&self, client_ip: IpAddr, raw_token: &str) -> Result<(), AppError> {
        if raw_token.len() > 128 || raw_token.is_empty() {
            return Err(AppError::InvalidAccountToken);
        }
        let now = self.clock.now();
        let rule = self.config.rate_limits.login_per_ip;
        let key = login_ip_key(client_ip).replace("login:", "verify:");
        self.enforce(&key, rule, now).await?;
        self.limiter.record(&key, rule, now).await?;
        let digest = self.tokens.digest(raw_token);
        match self.users.verify_email_with_token(digest, now).await? {
            VerifyEmailOutcome::Verified => Ok(()),
            VerifyEmailOutcome::Invalid => Err(AppError::InvalidAccountToken),
            VerifyEmailOutcome::AddressInUse => Err(AppError::EmailAddressInUse),
        }
    }

    pub(super) async fn send_email_verification(
        &self,
        user_id: UserId,
        email: &EmailAddress,
    ) -> Result<(), AppError> {
        let (delivery, public_url) = self.email_delivery()?;
        let now = self.clock.now();
        let token = self.tokens.generate();
        if !self
            .users
            .issue_email_verification_token(
                user_id,
                email,
                token.digest,
                now,
                now + EMAIL_VERIFICATION_TTL,
            )
            .await?
        {
            return Ok(());
        }
        let link = format!("{public_url}/verify-email?token={}", token.raw);
        delivery
            .send(
                email,
                "Confirm your RustChat email address",
                &format!("Confirm this address for your RustChat account by opening this link:\n\n{link}\n\nThis link expires in 24 hours. If you did not expect this message, you can ignore it."),
            )
            .await
    }

    pub async fn complete_password_reset(
        &self,
        raw_token: &str,
        new_password: String,
    ) -> Result<(), AppError> {
        if raw_token.len() > 128 || raw_token.is_empty() {
            return Err(AppError::InvalidAccountToken);
        }
        let password = PlainPassword::parse_new(new_password)?;
        let hash = self.hasher.hash(password).await?;
        let digest = self.tokens.digest(raw_token);
        if self
            .users
            .reset_password_with_token(digest, hash, self.clock.now())
            .await?
        {
            Ok(())
        } else {
            Err(AppError::InvalidAccountToken)
        }
    }
}
