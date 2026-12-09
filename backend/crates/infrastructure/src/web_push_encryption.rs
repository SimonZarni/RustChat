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
mod tests;
