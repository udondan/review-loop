//! Comments that hold several findings, such as review bodies with findings
//! outside the diff, and how they are taken apart.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Deserialize;

use super::Condition;

static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?m)^> ?").expect("valid regex"));

/// Where a comment with several findings is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// The body of a review.
    Reviews,
    /// A comment on the conversation of the pull request.
    IssueComments,
}

/// How the findings in a comment are found. `item` matches one finding each;
/// its named groups `path`, `line`, `title` and `text` are read, and `text`
/// or `title` must be part of it. With `section`, items are only searched in
/// what each match of `section` captures in its group `body`; the group
/// `path` of a section is the path of the items in it that have none.
///
/// ```toml
/// [[split]]
/// in = "reviews"
/// when = { body_regex = "Additional findings" }
/// item = '(?m)^- `(?P<path>[^`]+)` — (?P<text>.+)$'
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    #[serde(rename = "in")]
    pub place: Place,
    /// The comments the rule applies to. Default: every comment of the bot.
    pub when: Option<Condition>,
    /// Remove the `>` of quoted lines before items are searched; a section
    /// is found in the body as it is, so it can end with the quote.
    #[serde(default)]
    pub unquote: bool,
    pub section: Option<Groups>,
    pub item: Item,
}

/// A regular expression with named groups, compiled when the configuration
/// is loaded.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct Groups(Regex);

impl TryFrom<String> for Groups {
    type Error = regex::Error;

    fn try_from(source: String) -> Result<Self, Self::Error> {
        Regex::new(&source).map(Self)
    }
}

impl Groups {
    /// The groups of the first match in `text`.
    pub fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.0.captures(text)
    }
}

/// The expression of one finding: [`Groups`] with a group `text` or `title`,
/// so that every finding it matches has a text.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct Item(Regex);

impl TryFrom<String> for Item {
    type Error = String;

    fn try_from(source: String) -> Result<Self, Self::Error> {
        let regex = Regex::new(&source).map_err(|e| e.to_string())?;
        if regex
            .capture_names()
            .flatten()
            .any(|name| name == "text" || name == "title")
        {
            Ok(Self(regex))
        } else {
            Err(format!("{source:?} has no group `text` or `title`"))
        }
    }
}

/// One finding of a comment with several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub path: Option<String>,
    pub line: Option<u64>,
    /// The title and the text, as far as they are given.
    pub text: String,
}

impl Split {
    /// The findings of `body`, in order.
    pub fn parts(&self, body: &str) -> Vec<Part> {
        if self.when.as_ref().is_some_and(|w| !w.matches(body)) {
            return Vec::new();
        }
        let Some(section) = &self.section else {
            return self.items(body, None);
        };
        section
            .0
            .captures_iter(body)
            .flat_map(|caps| {
                let text = caps.name("body").map_or(&caps[0], |m| m.as_str());
                self.items(text, group(&caps, "path").as_deref())
            })
            .collect()
    }

    fn items(&self, text: &str, path: Option<&str>) -> Vec<Part> {
        let unquoted;
        let text = if self.unquote {
            unquoted = QUOTE.replace_all(text, "");
            &*unquoted
        } else {
            text
        };
        self.item
            .0
            .captures_iter(text)
            .filter_map(|caps| {
                let text = [group(&caps, "title"), group(&caps, "text")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("\n\n");
                (!text.is_empty()).then(|| Part {
                    path: group(&caps, "path")
                        .or_else(|| path.map(str::to_owned))
                        .map(|p| p.replace(ZERO_WIDTH_SPACE, "")),
                    line: group(&caps, "line").and_then(|l| l.parse().ok()),
                    text,
                })
            })
            .collect()
    }
}

/// Some bots break long paths with it.
const ZERO_WIDTH_SPACE: char = '\u{200b}';

/// The trimmed text of the group `name`, if it matched something.
fn group(caps: &Captures<'_>, name: &str) -> Option<String> {
    caps.name(name)
        .map(|m| m.as_str().trim().to_owned())
        .filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Split {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn finds_items_in_sections() {
        let rule = split(
            r#"
            in = "reviews"
            when = { body_regex = "Findings" }
            section = '(?s)<file (?P<path>\w+)>(?P<body>.*?)</file>'
            item = '(?m)^\* (?:(?P<line>\d+): )?(?:\*\*(?P<title>[^*]+)\*\* )?(?P<text>.*)$'
            "#,
        );
        let body = "Findings\n<file a>\n* 3: **Bad** It breaks.\n* Also this.\n* \n</file>\n\
                    <file b>\n* 9: **Worse**\n</file>\n* outside";
        assert_eq!(
            rule.parts(body),
            [
                Part {
                    path: Some("a".into()),
                    line: Some(3),
                    text: "Bad\n\nIt breaks.".into(),
                },
                Part {
                    path: Some("a".into()),
                    line: None,
                    text: "Also this.".into(),
                },
                Part {
                    path: Some("b".into()),
                    line: Some(9),
                    text: "**Worse**".into(),
                },
            ]
        );
        assert_eq!(rule.parts("<file a>\n* 3: x\n</file>"), []);
    }

    #[test]
    fn without_a_section_searches_the_whole_body() {
        let rule = split(
            r#"
            in = "issue_comments"
            section = '(?s)<s>.*?</s>'
            item = '(?m)^- `(?P<path>[^`]+)` (?P<text>.+)$'
            "#,
        );
        assert_eq!(rule.place, Place::IssueComments);
        assert_eq!(
            rule.parts("<s>\n- `x.rs` One.\n</s>")[0],
            Part {
                path: Some("x.rs".into()),
                line: None,
                text: "One.".into(),
            }
        );
        let rule = split("in = \"reviews\"\nitem = '- (?P<text>.+)'");
        assert_eq!(rule.parts("- a\n- b").len(), 2);
        let rule = split(
            "in = \"reviews\"\nunquote = true\nitem = '(?m)^`(?P<path>[^`]+)` (?P<text>.+)$'",
        );
        assert_eq!(
            rule.parts("> `a/\u{200b}b.rs` Quoted.\n> `c.rs` Too.")[1],
            Part {
                path: Some("c.rs".into()),
                line: None,
                text: "Too.".into(),
            }
        );
        let rule = split(
            "in = \"reviews\"\nunquote = true\nsection = '(?:^|\\n)(?P<body>(?:>[^\\n]*\\n?)+)'\n\
             item = '(?m)^`(?P<path>[^`]+)` (?P<text>.+)$'",
        );
        assert_eq!(
            rule.parts("> `a/\u{200b}b.rs` Quoted.\nOutside.\n`c.rs` Not quoted.")[0],
            Part {
                path: Some("a/b.rs".into()),
                line: None,
                text: "Quoted.".into(),
            }
        );
        assert!(toml::from_str::<Split>("in = \"reviews\"\nitem = '('").is_err());
        let error = toml::from_str::<Split>("in = \"reviews\"\nitem = '(?P<path>.+)'")
            .unwrap_err()
            .to_string();
        assert!(error.contains("has no group `text` or `title`"), "{error}");
    }
}
