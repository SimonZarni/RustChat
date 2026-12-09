use super::*;

#[test]
fn names_are_trimmed_and_bounded() {
    assert_eq!(
        ConversationName::parse("  Weekend plans \t")
            .unwrap()
            .as_str(),
        "Weekend plans"
    );
    assert_eq!(
        ConversationName::parse("   "),
        Err(ConversationNameError::Empty)
    );
    assert_eq!(
        ConversationName::parse(""),
        Err(ConversationNameError::Empty)
    );
    assert_eq!(
        ConversationName::parse(&"x".repeat(CONVERSATION_NAME_MAX_CHARS + 1)),
        Err(ConversationNameError::TooLong)
    );
    assert!(ConversationName::parse(&"x".repeat(CONVERSATION_NAME_MAX_CHARS)).is_ok());
    // The limit counts characters, not bytes.
    assert!(ConversationName::parse(&"é".repeat(CONVERSATION_NAME_MAX_CHARS)).is_ok());
}

#[test]
fn control_characters_are_rejected() {
    assert_eq!(
        ConversationName::parse("a\nb"),
        Err(ConversationNameError::ControlCharacters)
    );
    assert_eq!(
        ConversationName::parse("a\u{0}b"),
        Err(ConversationNameError::ControlCharacters)
    );
}
