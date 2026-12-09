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
    let shared = p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua_public.as_affine());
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
