use super::*;

#[test]
fn content_must_be_nonblank_and_bounded() {
    assert_eq!(
        MessageContent::parse(" \n ".into()),
        Err(MessageContentError::Empty)
    );
    assert_eq!(
        MessageContent::parse("x".repeat(MESSAGE_MAX_CHARS + 1)),
        Err(MessageContentError::TooLong)
    );
    assert_eq!(
        MessageContent::parse("x".repeat(MESSAGE_MAX_CHARS))
            .unwrap()
            .as_str()
            .len(),
        MESSAGE_MAX_CHARS
    );
}

#[test]
fn maximum_unicode_content_fits_the_byte_ceiling() {
    let value = "🦀".repeat(MESSAGE_MAX_CHARS);
    let parsed = MessageContent::parse(value).unwrap();
    assert_eq!(parsed.as_str().len(), MESSAGE_MAX_BYTES);
}

#[test]
fn reaction_emoji_is_trimmed_and_bounded() {
    assert_eq!(ReactionEmoji::parse(" 👍 ".into()).unwrap().as_str(), "👍");
    assert_eq!(
        ReactionEmoji::parse(" \n ".into()),
        Err(ReactionEmojiError::Empty)
    );
    assert_eq!(
        ReactionEmoji::parse("👍".repeat(17)),
        Err(ReactionEmojiError::TooLong)
    );
    assert_eq!(
        ReactionEmoji::parse("not emoji".into()),
        Err(ReactionEmojiError::Unsupported)
    );
}
