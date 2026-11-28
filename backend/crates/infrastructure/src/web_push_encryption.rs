//! Web Push message encryption (RFC 8291, `aes128gcm` content coding).
//!
//! The record format and AEAD come from `ece-native`; this module only does what
//! the RFC assigns to the application server: an ephemeral P-256 key agreement
//! with the browser's key, and the HKDF step that mixes in the subscription's
//! authentication secret. It is checked against the example in RFC 8291
//! appendix A (see the tests).

use hkdf::Hkdf;
use p256::{PublicKey, SecretKey, elliptic_curve::sec1::ToSec1Point};
use sha2::Sha256;

/// Record size written in the content-coding header (RFC 8291 section 4).
const RECORD_SIZE: u32 = 4096;

/// Length of the subscription's authentication secret.
pub(crate) const AUTH_SECRET_LEN: usize = 16;

#[derive(Debug)]
pub(crate) enum EncryptionError {
    /// The message does not fit in a single record.
    MessageTooLarge,
    /// The system random number generator failed.
    Random,
    Ece(ece_native::Error),
}

impl std::fmt::Display for EncryptionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MessageTooLarge => f.write_str("web push message is too large"),
            Self::Random => f.write_str("could not generate random bytes"),
            Self::Ece(error) => write!(f, "web push encryption failed: {error}"),
        }
    }
}

/// Encrypts `message` for the browser identified by its public key and auth secret.
pub(crate) fn encrypt(
    message: &[u8],
    browser_public: &PublicKey,
    auth_secret: &[u8; AUTH_SECRET_LEN],
) -> Result<Vec<u8>, EncryptionError> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|_| EncryptionError::Random)?;
    let mut secret_bytes = [0u8; 32];
    // Rejection sampling: a random 32-byte string is a valid P-256 scalar except
    // with negligible probability, in which case a fresh one is drawn.
    let server_secret = loop {
        getrandom::fill(&mut secret_bytes).map_err(|_| EncryptionError::Random)?;
        if let Ok(secret) = SecretKey::from_slice(&secret_bytes) {
            break secret;
        }
    };
    encrypt_with(salt, message, &server_secret, browser_public, auth_secret)
}

fn encrypt_with(
    salt: [u8; 16],
    message: &[u8],
    server_secret: &SecretKey,
    browser_public: &PublicKey,
    auth_secret: &[u8; AUTH_SECRET_LEN],
) -> Result<Vec<u8>, EncryptionError> {
    let server_public = server_secret.public_key();
    let shared = p256::ecdh::diffie_hellman(
        server_secret.to_nonzero_scalar(),
        browser_public.as_affine(),
    );
    let ikm = derive_ikm(
        auth_secret,
        shared.raw_secret_bytes().as_slice(),
        browser_public,
        &server_public,
    );
    let key_id = server_public.to_sec1_point(false);
    // Everything goes in a single record: the message plus the delimiter byte and
    // the 16-byte AEAD tag must fit in the 4096-byte record size RFC 8291 uses
    // (push services reject larger payloads anyway).
    if message.len() + 17 > RECORD_SIZE as usize {
        return Err(EncryptionError::MessageTooLarge);
    }
    ece_native::encrypt(
        ikm,
        salt,
        key_id.as_bytes(),
        Some(message.to_vec()).into_iter(),
        RECORD_SIZE,
    )
    .map_err(EncryptionError::Ece)
}

/// `IKM = HKDF(salt = auth_secret, ikm = ECDH secret, info = "WebPush: info" || 0 || ua_public || as_public)` (RFC 8291 section 3.4).
fn derive_ikm(
    auth_secret: &[u8; AUTH_SECRET_LEN],
    shared_secret: &[u8],
    browser_public: &PublicKey,
    server_public: &PublicKey,
) -> [u8; 32] {
    let mut info = Vec::with_capacity(14 + 65 + 65);
    info.extend_from_slice(b"WebPush: info\0");
    info.extend_from_slice(browser_public.to_sec1_point(false).as_bytes());
    info.extend_from_slice(server_public.to_sec1_point(false).as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth_secret), shared_secret)
        .expand(&info, &mut ikm)
        .expect("32 bytes is a valid HKDF-SHA-256 output length");
    ikm
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

    fn decode(value: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(value).unwrap()
    }

    // RFC 8291 appendix A.
    const PLAINTEXT: &[u8] = b"When I grow up, I want to be a watermelon";
    const CIPHERTEXT: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const UA_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AS_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const AS_PUBLIC: &str =
        "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const SHARED: &str = "kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs";
    const IKM: &str = "S4lYMb_L0FxCeq0WhDx813KgSYqU26kOyzWUdsXYyrg";

    fn auth() -> [u8; AUTH_SECRET_LEN] {
        decode(AUTH).try_into().unwrap()
    }

    #[test]
    fn key_agreement_and_ikm_match_the_rfc_example() {
        let ua_public = PublicKey::from_sec1_bytes(&decode(UA_PUBLIC)).unwrap();
        let as_secret = SecretKey::from_slice(&decode(AS_PRIVATE)).unwrap();
        let as_public = PublicKey::from_sec1_bytes(&decode(AS_PUBLIC)).unwrap();
        assert_eq!(as_secret.public_key(), as_public);
        let shared =
            p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua_public.as_affine());
        assert_eq!(
            shared.raw_secret_bytes().as_slice(),
            decode(SHARED).as_slice()
        );
        assert_eq!(
            derive_ikm(
                &auth(),
                shared.raw_secret_bytes().as_slice(),
                &ua_public,
                &as_public
            )
            .as_slice(),
            decode(IKM).as_slice()
        );
    }

    #[test]
    fn encrypted_record_matches_the_rfc_example() {
        let ua_public = PublicKey::from_sec1_bytes(&decode(UA_PUBLIC)).unwrap();
        let as_secret = SecretKey::from_slice(&decode(AS_PRIVATE)).unwrap();
        let salt: [u8; 16] = decode(SALT).try_into().unwrap();
        let ciphertext = encrypt_with(salt, PLAINTEXT, &as_secret, &ua_public, &auth()).unwrap();
        // The RFC's own text and ours agree byte for byte, header included.
        assert_eq!(ciphertext, decode(CIPHERTEXT));
    }

    #[test]
    fn random_encryption_decrypts_for_the_browser_and_never_repeats() {
        let browser_secret = SecretKey::from_slice(&decode(AS_PRIVATE)).unwrap();
        let browser_public = browser_secret.public_key();
        let auth = auth();
        let first = encrypt(b"I am the walrus", &browser_public, &auth).unwrap();
        let second = encrypt(b"I am the walrus", &browser_public, &auth).unwrap();
        assert_ne!(first, second, "salt and ephemeral key are fresh each time");
        for ciphertext in [first, second] {
            // Key id in the header is the server's ephemeral public key.
            let id_len = usize::from(ciphertext[20]);
            let server_public = PublicKey::from_sec1_bytes(&ciphertext[21..21 + id_len]).unwrap();
            let shared = p256::ecdh::diffie_hellman(
                browser_secret.to_nonzero_scalar(),
                server_public.as_affine(),
            );
            let ikm = derive_ikm(
                &auth,
                shared.raw_secret_bytes().as_slice(),
                &browser_public,
                &server_public,
            );
            assert_eq!(
                ece_native::decrypt(ikm, ciphertext).unwrap(),
                b"I am the walrus"
            );
        }
    }

    #[test]
    fn messages_that_do_not_fit_one_record_are_refused() {
        let browser_public = SecretKey::from_slice(&decode(AS_PRIVATE))
            .unwrap()
            .public_key();
        let largest = vec![b'a'; RECORD_SIZE as usize - 17];
        assert!(encrypt(&largest, &browser_public, &auth()).is_ok());
        let too_large = vec![b'a'; RECORD_SIZE as usize - 16];
        assert!(matches!(
            encrypt(&too_large, &browser_public, &auth()),
            Err(EncryptionError::MessageTooLarge)
        ));
    }

    #[test]
    fn a_tampered_record_or_the_wrong_auth_secret_is_rejected() {
        let browser_secret = SecretKey::from_slice(&decode(AS_PRIVATE)).unwrap();
        let browser_public = browser_secret.public_key();
        let mut ciphertext = encrypt(b"secret", &browser_public, &auth()).unwrap();
        let id_len = usize::from(ciphertext[20]);
        let server_public = PublicKey::from_sec1_bytes(&ciphertext[21..21 + id_len]).unwrap();
        let shared = p256::ecdh::diffie_hellman(
            browser_secret.to_nonzero_scalar(),
            server_public.as_affine(),
        );
        let wrong_ikm = derive_ikm(
            &[0u8; AUTH_SECRET_LEN],
            shared.raw_secret_bytes().as_slice(),
            &browser_public,
            &server_public,
        );
        assert!(ece_native::decrypt(wrong_ikm, ciphertext.clone()).is_err());
        let right_ikm = derive_ikm(
            &auth(),
            shared.raw_secret_bytes().as_slice(),
            &browser_public,
            &server_public,
        );
        let last = ciphertext.len() - 1;
        ciphertext[last] ^= 1;
        assert!(ece_native::decrypt(right_ikm, ciphertext).is_err());
    }
}
