//! Web Push delivery: VAPID application-server identification (RFC 8292),
//! payload encryption (RFC 8291, see `web_push_encryption`) and Rustls HTTPS.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use p256::{
    PublicKey, SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToSec1Point,
    pkcs8::DecodePrivateKey,
};
use rustchat_application::{
    error::AppError,
    ports::{WebPushDelivery, WebPushSubscription},
};
use time::OffsetDateTime;

use crate::web_push_encryption::{AUTH_SECRET_LEN, encrypt};

/// How long the push service may keep an undelivered message, and how long each
/// VAPID token is valid. RFC 8292 caps token lifetime at 24 hours.
const VALID_FOR_SECS: i64 = 12 * 60 * 60;

pub struct VapidWebPush {
    public_key: String,
    signing_key: SigningKey,
    subject: String,
    client: reqwest::Client,
}

impl VapidWebPush {
    pub fn new(
        public_key: String,
        private_key_pem: String,
        subject: String,
    ) -> Result<Self, AppError> {
        let secret = SecretKey::from_pkcs8_pem(&private_key_pem).map_err(AppError::internal)?;
        let derived = URL_SAFE_NO_PAD.encode(secret.public_key().to_sec1_point(false).as_bytes());
        if derived != public_key {
            return Err(AppError::internal(
                "Web Push VAPID public and private keys do not match",
            ));
        }
        Ok(Self {
            public_key,
            signing_key: SigningKey::from(&secret),
            subject,
            client: reqwest::Client::builder()
                .https_only(true)
                .build()
                .map_err(AppError::internal)?,
        })
    }

    /// `Authorization` header value: `vapid t=<ES256 JWT>, k=<application server public key>`.
    fn authorization(
        &self,
        endpoint: &reqwest::Url,
        now: OffsetDateTime,
    ) -> Result<String, AppError> {
        let token = sign_vapid_token(
            &self.signing_key,
            &endpoint.origin().ascii_serialization(),
            &self.subject,
            now.unix_timestamp() + VALID_FOR_SECS,
        )?;
        Ok(format!("vapid t={token}, k={}", self.public_key))
    }
}

/// An ES256 JWT with the `aud`, `exp` and `sub` claims RFC 8292 requires.
fn sign_vapid_token(
    key: &SigningKey,
    audience: &str,
    subject: &str,
    expires_at: i64,
) -> Result<String, AppError> {
    let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = serde_json::json!({ "aud": audience, "exp": expires_at, "sub": subject });
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).map_err(AppError::internal)?);
    let signing_input = format!("{header}.{payload}");
    // JWS ES256 is ECDSA over P-256 with SHA-256, with the signature as raw r || s.
    let signature: Signature = key.sign(signing_input.as_bytes());
    Ok(format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(signature.to_bytes())
    ))
}

#[async_trait::async_trait]
impl WebPushDelivery for VapidWebPush {
    fn public_key(&self) -> String {
        self.public_key.clone()
    }

    async fn send(
        &self,
        subscription: &WebPushSubscription,
        payload: &str,
    ) -> Result<bool, AppError> {
        let endpoint: reqwest::Url = subscription.endpoint.parse().map_err(AppError::internal)?;
        let p256dh = URL_SAFE_NO_PAD
            .decode(&subscription.p256dh)
            .map_err(AppError::internal)?;
        let auth_secret: [u8; AUTH_SECRET_LEN] = URL_SAFE_NO_PAD
            .decode(&subscription.auth_secret)
            .map_err(AppError::internal)?
            .try_into()
            .map_err(|_| AppError::internal("invalid web push authentication key"))?;
        let browser_public = PublicKey::from_sec1_bytes(&p256dh).map_err(AppError::internal)?;
        let body = encrypt(payload.as_bytes(), &browser_public, &auth_secret)
            .map_err(AppError::internal)?;
        let authorization = self.authorization(&endpoint, OffsetDateTime::now_utc())?;
        let response = self
            .client
            .post(endpoint)
            .header("TTL", VALID_FOR_SECS)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("Authorization", authorization)
            .body(body)
            .send()
            .await
            .map_err(AppError::internal)?;
        if response.status().is_success() {
            return Ok(true);
        }
        if response.status() == reqwest::StatusCode::GONE
            || response.status() == reqwest::StatusCode::NOT_FOUND
        {
            return Ok(false);
        }
        Err(AppError::internal(format!(
            "push service returned status {}",
            response.status()
        )))
    }
}

#[cfg(test)]
mod tests;
