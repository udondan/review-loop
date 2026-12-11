//! The text of a finding, reduced to what it says: two findings with the
//! same normalized text are the same finding.

use std::sync::LazyLock;

use regex::Regex;

/// `text` without HTML comments, markup and case: its words, lowercase and
/// separated by single spaces.
pub fn normalize(text: &str) -> String {
    static COMMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("valid regex"));
    COMMENT
        .replace_all(text, " ")
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_words() {
        assert_eq!(
            normalize("<!-- id:1 -->**P2** `Foo::bar` fails\n\n  on *empty*\r\ninput.<!--\nx\n-->"),
            "p2 foo bar fails on empty input"
        );
        assert_eq!(normalize("Ä ß é"), "ä ß é");
        assert_eq!(normalize("<!-- only -->"), "");
    }
}
