//! Password, email and account removal.

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangePassword {
    pub(super) current_password: String,
    pub(super) new_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountAction {
    pub(super) current_password: String,
    #[serde(default)]
    pub(super) confirm: bool,
}

pub async fn deactivate_account(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    ApiJson(body): ApiJson<AccountAction>,
) -> Result<(CookieJar, StatusCode), ApiError> {
    state
        .auth
        .deactivate_account(&auth, ip, body.current_password)
        .await?;
    Ok((jar.add(removal_cookie(&state)), StatusCode::NO_CONTENT))
}

pub async fn delete_account(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    ApiJson(body): ApiJson<AccountAction>,
) -> Result<(CookieJar, StatusCode), ApiError> {
    if !body.confirm {
        return Err(AppError::InvalidAccountConfirmation.into());
    }
    state
        .auth
        .delete_account(&auth, ip, body.current_password)
        .await?;
    Ok((jar.add(removal_cookie(&state)), StatusCode::NO_CONTENT))
}

#[derive(Serialize)]
pub struct EmailDto {
    /// The recovery address, or null when none is set.
    pub(super) email: Option<String>,
    pub(super) verified: bool,
}

impl From<rustchat_application::ports::EmailStatus> for EmailDto {
    fn from(status: rustchat_application::ports::EmailStatus) -> Self {
        Self {
            email: status.address.map(|address| address.as_str().to_owned()),
            verified: status.verified,
        }
    }
}

#[derive(Serialize)]
pub struct EmailEnvelope {
    pub(super) email: EmailDto,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetEmail {
    /// The new address; null or an empty string removes it.
    pub(super) email: Option<String>,
    pub(super) current_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyEmail {
    pub(super) token: String,
}

pub async fn email_status(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<EmailEnvelope>, ApiError> {
    let status = state.auth.email_status(auth.user.id).await?;
    Ok(Json(EmailEnvelope {
        email: status.into(),
    }))
}

pub async fn set_email(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<SetEmail>,
) -> Result<Json<EmailEnvelope>, ApiError> {
    let status = state
        .auth
        .set_email(&auth, ip, body.current_password, body.email.as_deref())
        .await?;
    Ok(Json(EmailEnvelope {
        email: status.into(),
    }))
}

pub async fn resend_email_verification(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<StatusCode, ApiError> {
    state.auth.resend_email_verification(&auth).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn verify_email(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<VerifyEmail>,
) -> Result<StatusCode, ApiError> {
    state.auth.verify_email(ip, &body.token).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn change_password(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<ChangePassword>,
) -> Result<StatusCode, ApiError> {
    state
        .auth
        .change_password(&auth, ip, body.current_password, body.new_password)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
