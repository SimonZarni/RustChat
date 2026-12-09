use super::*;

#[test]
fn username_is_normalized_to_lowercase() {
    assert_eq!(Username::parse("Alice_01").unwrap().as_str(), "alice_01");
}

#[test]
fn username_rejects_bad_input() {
    assert_eq!(Username::parse("ab"), Err(UsernameError::TooShort));
    assert_eq!(
        Username::parse(&"a".repeat(33)),
        Err(UsernameError::TooLong)
    );
    assert_eq!(
        Username::parse("bad name"),
        Err(UsernameError::InvalidCharacter)
    );
    assert_eq!(
        Username::parse("émile"),
        Err(UsernameError::InvalidCharacter)
    );
    assert_eq!(
        Username::parse("a-b-c"),
        Err(UsernameError::InvalidCharacter)
    );
}

#[test]
fn username_accepts_boundary_lengths() {
    assert!(Username::parse(&"a".repeat(3)).is_ok());
    assert!(Username::parse(&"a".repeat(32)).is_ok());
}

#[test]
fn new_password_policy_is_enforced() {
    assert_eq!(
        PlainPassword::parse_new("short".into()),
        Err(PasswordError::TooShort)
    );
    assert_eq!(
        PlainPassword::parse_new("x".repeat(129)),
        Err(PasswordError::TooLong)
    );
    assert!(PlainPassword::parse_new("x".repeat(12)).is_ok());
    assert!(PlainPassword::parse_new("x".repeat(128)).is_ok());
}

#[test]
fn login_input_only_bounds_length() {
    assert!(PlainPassword::from_login_input("short".into()).is_some());
    assert!(PlainPassword::from_login_input(String::new()).is_none());
    assert!(PlainPassword::from_login_input("x".repeat(129)).is_none());
}

#[test]
fn password_debug_is_redacted() {
    let password = PlainPassword::parse_new("correct horse battery".into()).unwrap();
    assert!(!format!("{password:?}").contains("correct"));
}

#[test]
fn email_address_is_normalized_and_rejects_malformed_values() {
    assert_eq!(
        EmailAddress::parse(" Alice@Example.COM ").unwrap().as_str(),
        "alice@example.com"
    );
    for invalid in [
        "",
        "alice",
        "@example.com",
        "alice@localhost",
        "a b@example.com",
    ] {
        assert!(EmailAddress::parse(invalid).is_err());
    }
}

#[test]
fn session_expiry_is_inclusive_of_the_expiry_instant() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let session = Session {
        id: SessionId::new(),
        user_id: UserId::new(),
        created_at: now,
        expires_at: now + time::Duration::hours(1),
    };
    assert!(!session.is_expired_at(now));
    assert!(session.is_expired_at(session.expires_at));
}

#[test]
fn ids_are_unique() {
    assert_ne!(UserId::new(), UserId::new());
}
