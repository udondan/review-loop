//! Conditions on the text of a comment, as written in the bot adapters.

use regex::Regex;
use serde::Deserialize;

/// A regular expression, compiled when the configuration is loaded.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct Pattern(Regex);

impl TryFrom<String> for Pattern {
    type Error = regex::Error;

    fn try_from(source: String) -> Result<Self, Self::Error> {
        Regex::new(&source).map(Self)
    }
}

impl Pattern {
    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text)
    }
}

/// A condition on a comment body. It holds when every part that is given
/// holds: `body_regex` matches, every condition in `all` holds and at least
/// one in `any` does. A condition must give at least one part.
///
/// ```toml
/// not_finding = { any = [
///   { body_regex = "Didn't find any major issues" },
///   { all = [{ body_regex = "^## Summary" }, { body_regex = "(?i)no issues" }] },
/// ] }
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "RawCondition")]
pub struct Condition {
    body_regex: Option<Pattern>,
    all: Vec<Condition>,
    any: Vec<Condition>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCondition {
    body_regex: Option<Pattern>,
    #[serde(default)]
    all: Vec<Condition>,
    #[serde(default)]
    any: Vec<Condition>,
}

impl TryFrom<RawCondition> for Condition {
    type Error = &'static str;

    fn try_from(raw: RawCondition) -> Result<Self, Self::Error> {
        if raw.body_regex.is_none() && raw.all.is_empty() && raw.any.is_empty() {
            return Err("a condition needs body_regex, a non-empty all or a non-empty any");
        }
        Ok(Self {
            body_regex: raw.body_regex,
            all: raw.all,
            any: raw.any,
        })
    }
}

impl Condition {
    pub fn matches(&self, body: &str) -> bool {
        self.body_regex.as_ref().is_none_or(|re| re.is_match(body))
            && self.all.iter().all(|c| c.matches(body))
            && (self.any.is_empty() || self.any.iter().any(|c| c.matches(body)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Wrapper {
        c: Condition,
    }

    fn parse(toml: &str) -> Result<Condition, toml::de::Error> {
        toml::from_str::<Wrapper>(toml).map(|w| w.c)
    }

    #[test]
    fn single_regex() {
        let c = parse(r#"c = { body_regex = "(?i)no issues" }"#).unwrap();
        assert!(c.matches("Found No Issues."));
        assert!(!c.matches("one issue"));
    }

    #[test]
    fn nested_any_and_all() {
        let c = parse(
            r#"c = { any = [
                { body_regex = "^skip" },
                { all = [{ body_regex = "a" }, { body_regex = "b" }] },
            ] }"#,
        )
        .unwrap();
        assert!(c.matches("skip this"));
        assert!(c.matches("b then a"));
        assert!(!c.matches("only a"));
        assert!(!c.matches("nothing"));
    }

    #[test]
    fn all_parts_must_hold() {
        let c = parse(r#"c = { body_regex = "x", any = [{ body_regex = "y" }] }"#).unwrap();
        assert!(c.matches("x y"));
        assert!(!c.matches("x"));
        assert!(!c.matches("y"));
    }

    #[test]
    fn rejects_invalid_conditions() {
        for (toml, message) in [
            ("c = {}", "a condition needs"),
            ("c = { any = [] }", "a condition needs"),
            (r#"c = { body_regex = "(" }"#, "regex parse error"),
            (r#"c = { body = "x" }"#, "unknown field"),
        ] {
            let err = parse(toml).unwrap_err().to_string();
            assert!(err.contains(message), "{toml}: {err}");
        }
    }
}
