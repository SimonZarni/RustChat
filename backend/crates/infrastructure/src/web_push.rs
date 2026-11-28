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
mod tests {
    use super::*;
    use p256::ecdsa::{VerifyingKey, signature::Verifier};
    use p256::pkcs8::EncodePrivateKey;

    fn key_pair() -> (String, String) {
        let mut bytes = [0u8; 32];
        let secret = loop {
            getrandom::fill(&mut bytes).unwrap();
            if let Ok(secret) = SecretKey::from_slice(&bytes) {
                break secret;
            }
        };
        let public = URL_SAFE_NO_PAD.encode(secret.public_key().to_sec1_point(false).as_bytes());
        let pem = secret.to_pkcs8_pem(Default::default()).unwrap().to_string();
        (public, pem)
    }

    #[test]
    fn rejects_mismatched_or_malformed_keys() {
        let (public, pem) = key_pair();
        let (other_public, _) = key_pair();
        assert!(
            VapidWebPush::new(
                public.clone(),
                pem.clone(),
                "mailto:ops@example.test".into()
            )
            .is_ok()
        );
        assert!(VapidWebPush::new(other_public, pem, "mailto:ops@example.test".into()).is_err());
        assert!(
            VapidWebPush::new(public, "not a pem".into(), "mailto:ops@example.test".into())
                .is_err()
        );
    }

    #[test]
    fn vapid_header_carries_a_valid_es256_token_for_the_push_origin() {
        let (public, pem) = key_pair();
        let push =
            VapidWebPush::new(public.clone(), pem, "mailto:ops@example.test".into()).unwrap();
        let endpoint: reqwest::Url = "https://push.example.test:8443/send/abc".parse().unwrap();
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        let header = push.authorization(&endpoint, now).unwrap();

        let rest = header.strip_prefix("vapid t=").expect("scheme and token");
        let (token, key) = rest.split_once(", k=").expect("public key parameter");
        assert_eq!(key, public);
        let mut parts = token.split('.');
        let (header_b64, payload_b64, signature_b64) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        assert!(parts.next().is_none());

        let jose: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header_b64).unwrap()).unwrap();
        assert_eq!(jose["alg"], "ES256");
        assert_eq!(jose["typ"], "JWT");
        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload_b64).unwrap()).unwrap();
        // The audience is the push service origin (scheme, host and port), never the full URL.
        assert_eq!(claims["aud"], "https://push.example.test:8443");
        assert_eq!(claims["sub"], "mailto:ops@example.test");
        assert_eq!(claims["exp"], 1_800_000_000 + VALID_FOR_SECS);

        let verifying =
            VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(key).unwrap()).unwrap();
        let signature_bytes = URL_SAFE_NO_PAD.decode(signature_b64).unwrap();
        assert_eq!(signature_bytes.len(), 64, "ES256 signatures are raw r || s");
        let signature = Signature::from_slice(&signature_bytes).unwrap();
        verifying
            .verify(format!("{header_b64}.{payload_b64}").as_bytes(), &signature)
            .unwrap();
        // A different message must not verify under the same signature.
        assert!(verifying.verify(b"tampered", &signature).is_err());
    }
}
