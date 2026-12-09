use super::*;

#[test]
fn short_messages_are_returned_whole_with_whitespace_collapsed() {
    assert_eq!(snippet("  see you\n\n at   five ", "AT"), "see you at five");
}

#[test]
fn long_messages_are_cut_around_the_first_match() {
    let content = format!("{} needle {}", "a".repeat(300), "b".repeat(300));
    let text = snippet(&content, "NEEDLE");
    assert!(text.starts_with('…') && text.ends_with('…'));
    assert!(text.contains("needle"));
    assert!(text.chars().count() <= 2 * SNIPPET_CONTEXT_CHARS + "needle".len() + 2);
}

#[test]
fn a_match_at_the_start_has_no_leading_ellipsis() {
    let text = snippet(&format!("needle {}", "x".repeat(400)), "needle");
    assert!(text.starts_with("needle") && text.ends_with('…'));
}

#[test]
fn works_for_accents_and_scripts_without_spaces() {
    assert_eq!(snippet("Café au lait", "CAFÉ"), "Café au lait");
    let thai = format!("{}สวัสดีครับ{}", "ก".repeat(200), "ข".repeat(200));
    assert!(snippet(&thai, "สวัสดี").contains("สวัสดี"));
}

#[test]
fn falls_back_to_the_start_when_lowercasing_changes_the_length() {
    // 'İ' lower-cases to two characters, so offsets cannot be trusted.
    let text = snippet("İİİ hello", "hello");
    assert!(text.starts_with("İİİ"));
}

#[test]
fn like_wildcards_are_escaped() {
    assert_eq!(escape_like(r"100%_\done"), r"100\%\_\\done");
    assert_eq!(escape_like("plain"), "plain");
}
