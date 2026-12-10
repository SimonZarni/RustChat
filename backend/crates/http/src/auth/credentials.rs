//! Registration, sign-in, sign-out and password reset.

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    pub(super) username: String,
    pub(super) password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordResetRequest {
    pub(super) email: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordResetCompletion {
    pub(super) token: String,
    pub(super) new_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterRequest {
    pub(super) username: String,
    pub(super) password: String,
    #[serde(default)]
    pub(super) email: Option<String>,
}

pub async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<RegisterRequest>,
) -> Result<(StatusCode, Json<UserEnvelope>), ApiError> {
    let user = state
        .auth
        .register_with_email(ip, &body.username, body.email.as_deref(), body.password)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(UserEnvelope {
            user: UserDto::from(&user),
        }),
    ))
}

pub async fn request_password_reset(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<PasswordResetRequest>,
) -> Result<StatusCode, ApiError> {
    state.auth.request_password_reset(ip, &body.email).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn complete_password_reset(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PasswordResetCompletion>,
) -> Result<StatusCode, ApiError> {
    state
        .auth
        .complete_password_reset(&body.token, body.new_password)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    ApiJson(body): ApiJson<Credentials>,
) -> Result<(StatusCode, CookieJar, Json<serde_json::Value>), ApiError> {
    match state
        .auth
        .login_step(ip, &body.username, body.password)
        .await?
    {
        LoginOutcome::Session(LoginResult { user, token, .. }) => Ok((
            StatusCode::OK,
            jar.add(session_cookie(&state, token)),
            Json(serde_json::json!({ "user": UserDto::from(&user) })),
        )),
        // No session yet: the client finishes with the code from the second factor.
        LoginOutcome::MfaRequired { challenge } => Ok((
            StatusCode::ACCEPTED,
            jar,
            Json(serde_json::json!({ "mfa_required": true, "mfa_token": challenge })),
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MfaLogin {
    pub(super) mfa_token: String,
    pub(super) code: String,
}

pub async fn login_mfa(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    ApiJson(body): ApiJson<MfaLogin>,
) -> Result<(CookieJar, Json<UserEnvelope>), ApiError> {
    let LoginResult { user, token, .. } = state
        .auth
        .complete_mfa_login(ip, &body.mfa_token, &body.code)
        .await?;
    Ok((
        jar.add(session_cookie(&state, token)),
        Json(UserEnvelope {
            user: UserDto::from(&user),
        }),
    ))
}

pub async fn logout(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), ApiError> {
    state.auth.logout(&auth).await?;
    Ok((jar.add(removal_cookie(&state)), StatusCode::NO_CONTENT))
}
