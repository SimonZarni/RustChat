use super::*;

#[test]
fn a_title_is_trimmed() {
    assert_eq!(post_title("  How do I?  ").unwrap(), "How do I?");
}

#[test]
fn empty_long_and_multiline_titles_are_refused() {
    let long = "a".repeat(MAX_POST_TITLE_CHARS + 1);
    for title in ["", "   ", "two\nlines", long.as_str()] {
        assert!(post_title(title).is_err(), "{title:?}");
    }
    assert!(post_title(&"é".repeat(MAX_POST_TITLE_CHARS)).is_ok());
}
