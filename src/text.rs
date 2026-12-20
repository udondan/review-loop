//! Text for the output.

/// `text` on one line. Texts come from pull requests, so line breaks and
/// control characters can't get through to the terminal.
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace()
        .map(|word| word.replace(unsafe_char, "?"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Control characters, and the formatting characters that reorder text.
fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
}
