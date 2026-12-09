use super::*;

fn engine() -> AesGcmTotpEngine {
    AesGcmTotpEngine::new([7u8; 32], "RustChat")
}

const RFC_SECRET: &[u8] = b"12345678901234567890";

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds).unwrap()
}

#[test]
fn matches_the_rfc_6238_sha1_test_vectors() {
    // RFC 6238 appendix B lists 8-digit codes; the six-digit code is their last six digits.
    let engine = engine();
    for (time, code) in [
        (59, "287082"),
        (1_111_111_109, "081804"),
        (20_000_000_000, "353130"),
    ] {
        assert_eq!(
            engine.matching_step(RFC_SECRET, code, at(time)),
            Some(time / 30),
            "time {time}"
        );
    }
}

#[test]
fn accepts_one_step_of_clock_skew_but_no_more() {
    let engine = engine();
    // 287082 is the code for the step containing t = 59 (step 1).
    assert_eq!(
        engine.matching_step(RFC_SECRET, "287082", at(59 + 30)),
        Some(1)
    );
    assert_eq!(engine.matching_step(RFC_SECRET, "287082", at(29)), Some(1));
    assert_eq!(
        engine.matching_step(RFC_SECRET, "287082", at(59 + 90)),
        None
    );
}

#[test]
fn rejects_malformed_and_wrong_codes() {
    let engine = engine();
    for code in ["", "12345", "1234567", "abcdef", "000000", "287 082"] {
        assert_eq!(
            engine.matching_step(RFC_SECRET, code, at(59)),
            None,
            "{code:?}"
        );
    }
}

#[test]
fn secrets_are_random_and_long_enough() {
    let engine = engine();
    let (a, b) = (
        engine.generate_secret().unwrap(),
        engine.generate_secret().unwrap(),
    );
    assert_eq!(a.len(), 20);
    assert_ne!(a, b);
}

#[test]
fn sealed_secrets_round_trip_only_for_their_owner_and_key() {
    let engine = engine();
    let (alice, bobby) = (UserId::new(), UserId::new());
    let secret = engine.generate_secret().unwrap();
    let sealed = engine.seal(alice, &secret).unwrap();

    assert_eq!(engine.open(alice, &sealed).unwrap(), secret);
    assert!(
        !sealed
            .ciphertext
            .windows(secret.len())
            .any(|w| w == secret.as_slice())
    );
    assert!(
        engine.open(bobby, &sealed).is_err(),
        "bound to the owning user"
    );
    let other_key = AesGcmTotpEngine::new([8u8; 32], "RustChat");
    assert!(
        other_key.open(alice, &sealed).is_err(),
        "bound to the server key"
    );

    let mut tampered = sealed.clone();
    tampered.ciphertext[0] ^= 1;
    assert!(engine.open(alice, &tampered).is_err());
    // Two seals of the same secret differ.
    assert_ne!(engine.seal(alice, &secret).unwrap(), sealed);
}

#[test]
fn the_provisioning_uri_names_the_issuer_and_account() {
    let uri = engine().provisioning_uri(RFC_SECRET, "alice").unwrap();
    assert!(uri.starts_with("otpauth://totp/"), "{uri}");
    assert!(uri.contains("RustChat"), "{uri}");
    assert!(uri.contains("alice"), "{uri}");
    assert!(
        uri.contains(&format!("secret={}", engine().base32(RFC_SECRET))),
        "{uri}"
    );
}
