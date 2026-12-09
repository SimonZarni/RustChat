use super::*;

// Low costs keep tests fast; production uses `Argon2Hasher::new`.
fn fast_hasher() -> Argon2Hasher {
    Argon2Hasher::with_costs(8, 1, 1).unwrap()
}

fn password(raw: &str) -> PlainPassword {
    PlainPassword::parse_new(raw.to_owned()).unwrap()
}

#[tokio::test]
async fn hashes_are_argon2id_and_salted() {
    let hasher = fast_hasher();
    let a = hasher
        .hash(password("correct horse battery"))
        .await
        .unwrap();
    let b = hasher
        .hash(password("correct horse battery"))
        .await
        .unwrap();
    assert!(a.starts_with("$argon2id$"), "unexpected format: {a}");
    assert_ne!(a, b, "salts must differ");
    assert!(!a.contains("correct horse"));
}

#[tokio::test]
async fn verify_accepts_right_and_rejects_wrong_password() {
    let hasher = fast_hasher();
    let hash = hasher
        .hash(password("correct horse battery"))
        .await
        .unwrap();
    assert!(
        hasher
            .verify(password("correct horse battery"), hash.clone())
            .await
            .unwrap()
    );
    assert!(
        !hasher
            .verify(password("incorrect horse battery"), hash)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn malformed_stored_hash_is_an_error_not_a_match() {
    let hasher = fast_hasher();
    let result = hasher
        .verify(password("correct horse battery"), "not-a-hash".into())
        .await;
    assert!(matches!(result, Err(AppError::Internal(_))));
}

#[tokio::test]
async fn dummy_verification_succeeds_without_matching() {
    let hasher = fast_hasher();
    hasher
        .verify_dummy(password("correct horse battery"))
        .await
        .unwrap();
}

#[test]
fn clock_has_microsecond_precision_like_postgres() {
    assert_eq!(SystemClock.now().nanosecond() % 1000, 0);
}

#[test]
fn tokens_are_unique_and_digest_matches() {
    let service = OsTokenService;
    let a = service.generate();
    let b = service.generate();
    assert_ne!(a.raw, b.raw);
    assert_eq!(a.raw.len(), 43, "256 bits as unpadded base64url");
    assert_eq!(a.digest, service.digest(&a.raw));
    assert_ne!(a.digest, b.digest);
}

#[test]
fn recovery_codes_are_grouped_unambiguous_and_distinct() {
    let service = OsTokenService;
    let codes: Vec<String> = (0..200).map(|_| service.recovery_code()).collect();
    for code in &codes {
        assert_eq!(code.len(), 19, "{code}");
        for (index, character) in code.chars().enumerate() {
            if index % 5 == 4 {
                assert_eq!(character, '-', "{code}");
            } else {
                assert!(
                    "abcdefghjkmnpqrstuvwxyz23456789".contains(character),
                    "{character:?} in {code}"
                );
            }
        }
    }
    let distinct: std::collections::HashSet<_> = codes.iter().collect();
    assert_eq!(distinct.len(), codes.len());
}
