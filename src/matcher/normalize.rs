//! The text of a finding without what changes between two postings of it:
//! two findings with the same normalized text are the same finding.

use std::sync::LazyLock;

use regex::Regex;

/// `text` without HTML comments, in lowercase and with single spaces.
/// Punctuation stays: in code, `<` and `>` are different findings.
pub fn normalize(text: &str) -> String {
    static COMMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("valid regex"));
    COMMENT
        .replace_all(text, " ")
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_the_text_says() {
        assert_eq!(
            normalize("<!-- id:1 -->**P2** `Foo::bar` fails\n\n  on *empty*\r\ninput.<!--\nx\n-->"),
            "**p2** `foo::bar` fails on *empty* input."
        );
        assert_ne!(
            normalize("`count < 0` is wrong"),
            normalize("`count > 0` is wrong")
        );
        assert_eq!(normalize("Ä  ß"), "ä ß");
        assert_eq!(normalize("<!-- only -->"), "");
    }
}
