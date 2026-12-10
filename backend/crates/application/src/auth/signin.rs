//! Registration and sign-in.

use super::*;

impl AuthService {
    pub async fn register(
        &self,
        client_ip: IpAddr,
        username: &str,
        password: String,
    ) -> Result<User, AppError> {
        self.register_with_email(client_ip, username, None, password)
            .await
    }

    pub async fn register_with_email(
        &self,
        client_ip: IpAddr,
        username: &str,
        email: Option<&str>,
        password: String,
    ) -> Result<User, AppError> {
        if self.config.registration == RegistrationPolicy::Closed {
            return Err(AppError::RegistrationClosed);
        }
        // Every attempt counts, including invalid ones, so bulk probing of
        // username availability is bounded too. Checked before any hashing.
        let now = self.clock.now();
        let rule = self.config.rate_limits.register_per_ip;
        let key = register_ip_key(client_ip);
        self.enforce(&key, rule, now).await?;
        self.limiter.record(&key, rule, now).await?;

        let username = Username::parse(username)?;
        let email = email.map(EmailAddress::parse).transpose()?;
        let password = PlainPassword::parse_new(password)?;
        let password_hash = self.hasher.hash(password).await?;

        let user = User {
            id: UserId::new(),
            username,
            created_at: self.clock.now(),
        };
        let outcome = self
            .users
            .create(NewUser {
                id: user.id,
                username: user.username.clone(),
                email: email.clone(),
                password_hash,
                created_at: user.created_at,
            })
            .await?;
        match outcome {
            CreateUserOutcome::Created => {
                // Best effort: the account exists either way, and the owner can
                // ask for another email from their settings.
                if let (Some(email), true) = (email, self.email_delivery.is_some())
                    && let Err(error) = self.send_email_verification(user.id, &email).await
                {
                    tracing::warn!(%error, "verification email could not be sent at registration");
                }
                Ok(user)
            }
            CreateUserOutcome::UsernameTaken => Err(AppError::UsernameTaken),
            CreateUserOutcome::EmailTaken => Err(AppError::EmailTaken),
        }
    }

    /// Verify credentials and start a new session. Unknown users, malformed
    /// usernames and wrong passwords are indistinguishable to the caller.
    ///
    /// Rate limits are enforced before any password work. Every attempt
    /// counts against the client network; failures also count against the
    /// username, and a success clears that username's failures.
    pub async fn login(
        &self,
        client_ip: IpAddr,
        username: &str,
        password: String,
    ) -> Result<LoginResult, AppError> {
        match self.login_step(client_ip, username, password).await? {
            LoginOutcome::Session(result) => Ok(result),
            LoginOutcome::MfaRequired { .. } => Err(AppError::MfaRequired),
        }
    }

    /// The password step of a login: a session, or a challenge when the account
    /// has a second factor. The limits and error behaviour are those of `login`.
    pub async fn login_step(
        &self,
        client_ip: IpAddr,
        username: &str,
        password: String,
    ) -> Result<LoginOutcome, AppError> {
        let now = self.clock.now();
        let limits = self.config.rate_limits;
        let ip_key = login_ip_key(client_ip);
        let user_key = login_user_key(username);
        self.enforce(&ip_key, limits.login_per_ip, now).await?;
        self.enforce(&user_key, limits.login_failures_per_user, now)
            .await?;
        self.limiter
            .record(&ip_key, limits.login_per_ip, now)
            .await?;

        let result = self.verify_and_start_session(username, password).await;
        match &result {
            Err(AppError::InvalidCredentials) => {
                self.limiter
                    .record(&user_key, limits.login_failures_per_user, now)
                    .await?;
            }
            Ok(_) => self.limiter.reset(&user_key).await?,
            Err(_) => {}
        }
        result
    }

    pub(super) async fn verify_and_start_session(
        &self,
        username: &str,
        password: String,
    ) -> Result<LoginOutcome, AppError> {
        let Some(password) = PlainPassword::from_login_input(password) else {
            return Err(AppError::InvalidCredentials);
        };
        let credentials = match Username::parse(username) {
            Ok(username) => self.users.find_credentials(&username).await?,
            Err(_) => None,
        };
        let Some(credentials) = credentials else {
            self.hasher.verify_dummy(password).await?;
            return Err(AppError::InvalidCredentials);
        };
        if !self
            .hasher
            .verify(password, credentials.password_hash)
            .await?
        {
            return Err(AppError::InvalidCredentials);
        }

        if self.requires_second_factor(credentials.user.id).await? {
            let challenge = self.start_mfa_challenge(credentials.user.id).await?;
            return Ok(LoginOutcome::MfaRequired { challenge });
        }
        Ok(LoginOutcome::Session(
            self.start_session(credentials.user).await?,
        ))
    }

    /// Issue a session for a fully authenticated user.
    pub(super) async fn start_session(&self, user: User) -> Result<LoginResult, AppError> {
        // A new random token is issued on every login; a client-supplied
        // session identifier is never accepted, preventing fixation.
        let now = self.clock.now();
        let token = self.tokens.generate();
        let session = Session {
            id: SessionId::new(),
            user_id: user.id,
            created_at: now,
            expires_at: now + self.config.session_ttl,
        };
        self.sessions
            .insert(NewSession {
                session: session.clone(),
                token_digest: token.digest,
            })
            .await?;
        Ok(LoginResult {
            user,
            token: token.raw,
            session,
        })
    }
}
