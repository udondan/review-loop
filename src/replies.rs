//! The texts `rlp` posts, rendered from the templates in `[replies]`.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Deserialize;

/// Reply templates. Placeholders are written `{name}`; unknown ones stay as
/// they are.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replies {
    /// A rejected finding. Placeholders: `{reason}`.
    pub rejected: String,
    /// A finding that repeats a rejected one. Placeholders: `{url}` of the
    /// first finding and its `{reason}`.
    pub repeat: String,
    /// A fixed finding. Placeholders: `{sha}` of the fix and `{note}`, which
    /// is empty or the note with a space in front.
    pub fixed: String,
    /// A fix that was recorded with the wrong commit. Placeholders: `{sha}`
    /// of the fix, the `{wrong}` commit and `{note}`, like `fixed`.
    pub amended: String,
    /// The answer to a finding that is a comment on the conversation, which
    /// has no thread to reply in. Placeholders: `{url}` of the finding and
    /// the `{reply}` rendered from one of the other templates.
    pub comment: String,
    /// The answer to one of several findings in a review or comment.
    /// Placeholders: `{url}` of the review or comment, the `{title}` of the
    /// finding, which is its first line, and the `{reply}`.
    pub part: String,
    /// A finding that a rule covers. Placeholders: the `{reply}` of the rule
    /// and its ID, `{rule}`.
    pub rule: String,
}

impl Replies {
    pub fn rejected(&self, reason: &str) -> String {
        render(&self.rejected, &[("reason", reason)])
    }

    pub fn repeat(&self, url: &str, reason: &str) -> String {
        render(&self.repeat, &[("url", url), ("reason", reason)])
    }

    pub fn fixed(&self, sha: &str, note: Option<&str>) -> String {
        let note = note
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map_or_default(|n| format!(" {n}"));
        render(&self.fixed, &[("sha", sha), ("note", &note)])
    }

    pub fn amended(&self, sha: &str, wrong: &str, note: Option<&str>) -> String {
        let note = note
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map_or_default(|n| format!(" {n}"));
        render(
            &self.amended,
            &[("sha", sha), ("wrong", wrong), ("note", &note)],
        )
    }

    pub fn comment(&self, url: &str, reply: &str) -> String {
        render(&self.comment, &[("url", url), ("reply", reply)])
    }

    pub fn rule(&self, reply: &str, id: &str) -> String {
        render(&self.rule, &[("reply", reply), ("rule", id)])
    }

    pub fn part(&self, url: &str, finding: &str, reply: &str) -> String {
        render(
            &self.part,
            &[("url", url), ("title", title(finding)), ("reply", reply)],
        )
    }
}

/// The first line of a finding with text, without the emphasis around it.
fn title(finding: &str) -> &str {
    let line = finding.lines().map(str::trim).find(|l| !l.is_empty());
    let line = line.unwrap_or_default();
    line.strip_prefix("**")
        .and_then(|l| l.strip_suffix("**"))
        .unwrap_or(line)
}

fn render(template: &str, values: &[(&str, &str)]) -> String {
    static PLACEHOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{(\w+)\}").expect("valid regex"));
    PLACEHOLDER
        .replace_all(template, |caps: &Captures<'_>| {
            values
                .iter()
                .find(|(name, _)| *name == &caps[1])
                .map_or_else(|| caps[0].to_owned(), |(_, value)| (*value).to_owned())
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replies() -> Replies {
        Replies {
            rejected: "{reason}".into(),
            repeat: "Same as {url}: {reason}".into(),
            fixed: "Fixed in {sha}.{note} {unknown}".into(),
            amended: "Fixed in {sha}, not in {wrong}.{note}".into(),
            comment: "{url}\n\n{reply}".into(),
            part: "{url}\n\n> {title}\n\n{reply}".into(),
            rule: "{reply} ({rule})".into(),
        }
    }

    #[test]
    fn renders_templates() {
        let r = replies();
        assert_eq!(r.rejected("Not a bug {sha}"), "Not a bug {sha}");
        assert_eq!(
            r.repeat("https://x/1", "Deliberate."),
            "Same as https://x/1: Deliberate."
        );
        assert_eq!(r.fixed("abc1234", None), "Fixed in abc1234. {unknown}");
        assert_eq!(
            r.amended("abc1234", "def5678", Some("Added a test.")),
            "Fixed in abc1234, not in def5678. Added a test."
        );
        assert_eq!(
            r.fixed("abc1234", Some("  ")),
            "Fixed in abc1234. {unknown}"
        );
        assert_eq!(
            r.fixed("abc1234", Some("Added a test.")),
            "Fixed in abc1234. Added a test. {unknown}"
        );
        assert_eq!(r.comment("https://x/2", "{url}"), "https://x/2\n\n{url}");
        assert_eq!(
            r.part("https://x/3", "\n **Bad.**\n\nMore.", "No."),
            "https://x/3\n\n> Bad.\n\nNo."
        );
        assert_eq!(r.part("u", "**Bad**.", "No."), "u\n\n> **Bad**.\n\nNo.");
        assert_eq!(r.part("u", "", "No."), "u\n\n> \n\nNo.");
        assert_eq!(r.rule("Fine {url}.", "tests"), "Fine {url}. (tests)");
    }
}
