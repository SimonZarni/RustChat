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
        VapidWebPush::new(public, "not a pem".into(), "mailto:ops@example.test".into()).is_err()
    );
}

#[test]
fn vapid_header_carries_a_valid_es256_token_for_the_push_origin() {
    let (public, pem) = key_pair();
    let push = VapidWebPush::new(public.clone(), pem, "mailto:ops@example.test".into()).unwrap();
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

    let verifying = VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(key).unwrap()).unwrap();
    let signature_bytes = URL_SAFE_NO_PAD.decode(signature_b64).unwrap();
    assert_eq!(signature_bytes.len(), 64, "ES256 signatures are raw r || s");
    let signature = Signature::from_slice(&signature_bytes).unwrap();
    verifying
        .verify(format!("{header_b64}.{payload_b64}").as_bytes(), &signature)
        .unwrap();
    // A different message must not verify under the same signature.
    assert!(verifying.verify(b"tampered", &signature).is_err());
}
