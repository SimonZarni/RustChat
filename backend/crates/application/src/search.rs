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
mod tests;
