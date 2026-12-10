//! Two-step verification.

use super::*;

#[derive(Serialize)]
pub struct MfaStatusDto {
    /// The server can enrol authenticators (an encryption key is configured).
    pub(super) available: bool,
    pub(super) enabled: bool,
    pub(super) recovery_codes_remaining: u32,
}

#[derive(Serialize)]
pub struct MfaStatusEnvelope {
    pub(super) mfa: MfaStatusDto,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeginTotp {
    pub(super) current_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmTotp {
    pub(super) code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MfaReauth {
    pub(super) current_password: String,
    pub(super) code: String,
}

#[derive(Serialize)]
pub struct RecoveryCodesEnvelope {
    pub(super) recovery_codes: Vec<String>,
}

pub async fn mfa_status(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
) -> Result<Json<MfaStatusEnvelope>, ApiError> {
    let status = state.auth.mfa_status(auth.user.id).await?;
    Ok(Json(MfaStatusEnvelope {
        mfa: MfaStatusDto {
            available: status.available,
            enabled: status.enabled,
            recovery_codes_remaining: status.recovery_codes_remaining,
        },
    }))
}

pub async fn begin_totp(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<BeginTotp>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let enrollment = state
        .auth
        .begin_totp_enrollment(&auth, ip, body.current_password)
        .await?;
    Ok(Json(serde_json::json!({
        "secret": enrollment.secret_base32,
        "otpauth_uri": enrollment.provisioning_uri,
    })))
}

pub async fn confirm_totp(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ApiJson(body): ApiJson<ConfirmTotp>,
) -> Result<Json<RecoveryCodesEnvelope>, ApiError> {
    let recovery_codes = state
        .auth
        .confirm_totp_enrollment(&auth, &body.code)
        .await?;
    Ok(Json(RecoveryCodesEnvelope { recovery_codes }))
}

pub async fn disable_mfa(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<MfaReauth>,
) -> Result<StatusCode, ApiError> {
    state
        .auth
        .disable_mfa(&auth, ip, body.current_password, &body.code)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn regenerate_recovery_codes(
    State(state): State<AppState>,
    AuthUser(auth): AuthUser,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<MfaReauth>,
) -> Result<Json<RecoveryCodesEnvelope>, ApiError> {
    let recovery_codes = state
        .auth
        .regenerate_recovery_codes(&auth, ip, body.current_password, &body.code)
        .await?;
    Ok(Json(RecoveryCodesEnvelope { recovery_codes }))
}
