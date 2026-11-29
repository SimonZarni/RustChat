//! Message search: validation and result snippets.

/// Characters of context kept on each side of the first match.
const SNIPPET_CONTEXT_CHARS: usize = 70;

/// A window of `content` around the first case-insensitive occurrence of
/// `term`, with whitespace collapsed and `…` marking where text was cut.
/// Falls back to the start of the message when the match cannot be located
/// reliably (for example when lower-casing changes the text's length).
pub fn snippet(content: &str, term: &str) -> String {
    let collapsed: Vec<char> = content
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let lowered: Vec<char> = collapsed.iter().flat_map(|c| c.to_lowercase()).collect();
    let needle: Vec<char> = term.chars().flat_map(|c| c.to_lowercase()).collect();
    let start = if lowered.len() == collapsed.len() && !needle.is_empty() {
        lowered
            .windows(needle.len())
            .position(|window| window == needle.as_slice())
            .unwrap_or(0)
    } else {
        0
    };
    let match_end = (start + term.chars().count()).min(collapsed.len());
    let from = start.saturating_sub(SNIPPET_CONTEXT_CHARS);
    let to = (match_end + SNIPPET_CONTEXT_CHARS).min(collapsed.len());
    let mut text: String = collapsed[from..to].iter().collect();
    if from > 0 {
        text.insert(0, '…');
    }
    if to < collapsed.len() {
        text.push('…');
    }
    text
}

/// Escapes `\`, `%` and `_` so user text is matched literally by `LIKE`.
pub fn escape_like(term: &str) -> String {
    let mut escaped = String::with_capacity(term.len());
    for ch in term.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(test)]
mod tests {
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
}
