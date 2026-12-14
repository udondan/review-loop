//! Review bots: who they are and which of their comments are findings.
//!
//! Everything specific to a bot is data: the built-in adapters live in
//! `defaults/*.toml`, and users override or add bots in their configuration.

mod condition;
mod outcome;
mod request;
mod split;

use std::collections::BTreeMap;

use serde::Deserialize;

pub use condition::{Condition, Pattern};
pub use outcome::{Outcome, ReportedIn, State, Verdict};
pub use request::Request;
pub use split::{Groups, Item, Part, Place, Split};

/// The built-in adapters, by name.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("claude", include_str!("defaults/claude.toml")),
    ("coderabbit", include_str!("defaults/coderabbit.toml")),
    ("codex", include_str!("defaults/codex.toml")),
    ("copilot", include_str!("defaults/copilot.toml")),
    ("cubic", include_str!("defaults/cubic.toml")),
    ("cursor", include_str!("defaults/cursor.toml")),
    ("gemini", include_str!("defaults/gemini.toml")),
    ("graphite", include_str!("defaults/graphite.toml")),
    ("greptile", include_str!("defaults/greptile.toml")),
    ("qodo", include_str!("defaults/qodo.toml")),
    ("sourcery", include_str!("defaults/sourcery.toml")),
];

/// How a review bot is recognized and how its comments are read.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotSpec {
    /// Set to false to ignore a built-in bot.
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// The logins the bot posts with. `[bot]` at the end is optional: the
    /// GraphQL API leaves it out.
    pub logins: Vec<String>,
    /// The comments and reviews that show that the bot reviews the pull
    /// request, for an app that also comments for other reasons. A comment
    /// that reports a result always does. Default: every comment.
    pub took_part: Option<Condition>,
    #[serde(default)]
    pub issue_comments: IssueComments,
    /// Comments with several findings and how to take them apart.
    #[serde(default)]
    pub split: Vec<Split>,
    /// The comments, reviews and checks that report what a review came to.
    #[serde(default)]
    pub outcome: Vec<Outcome>,
    /// How `rlp request` asks the bot for a review.
    #[serde(default)]
    pub request: Request,
    /// When `rlp ready` counts the bot as done.
    #[serde(default)]
    pub ready: Ready,
}

/// When `rlp ready` counts a bot as done.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    /// Whether `ready` waits for the bot. Default: if it took part in the
    /// pull request, its adapter describes its results and its request mode
    /// is not `off`.
    pub required: Option<bool>,
    /// How many reviews of the head must come to `clean` or `findings`.
    #[serde(default = "one")]
    pub clean_streak: u32,
    /// What a review the bot declined for the head means.
    #[serde(default)]
    pub on_declined: OnDeclined,
}

impl Default for Ready {
    fn default() -> Self {
        Self {
            required: None,
            clean_streak: one(),
            on_declined: OnDeclined::default(),
        }
    }
}

/// What `rlp ready` makes of a bot that declined to review the head.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnDeclined {
    /// The pull request is not ready, unless the bot is waived.
    #[default]
    Block,
    /// The bot is not required for the head; the other bots decide.
    Skip,
}

fn one() -> u32 {
    1
}

fn enabled() -> bool {
    true
}

/// How the comments of a bot on the conversation of a pull request are read.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueComments {
    /// Comments that match are status messages, summaries or errors. Every
    /// other comment of the bot is a finding.
    pub not_finding: Option<Condition>,
}

/// What a comment on the conversation of a pull request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentKind {
    /// A finding of the named bot.
    Finding,
    /// A status message, summary or error of a bot.
    NotFinding,
}

impl BotSpec {
    /// Whether the bot posts as `login`.
    pub fn has_login(&self, login: &str) -> bool {
        let login = strip_bot_suffix(login);
        self.logins
            .iter()
            .any(|l| strip_bot_suffix(l).eq_ignore_ascii_case(login))
    }

    pub fn classify_issue_comment(&self, body: &str) -> CommentKind {
        match &self.issue_comments.not_finding {
            Some(condition) if condition.matches(body) => CommentKind::NotFinding,
            _ => CommentKind::Finding,
        }
    }

    /// The findings in a comment with several, by the rules for `place`.
    pub fn parts(&self, place: Place, body: &str) -> Vec<Part> {
        self.split
            .iter()
            .filter(|rule| rule.place == place)
            .flat_map(|rule| rule.parts(body))
            .collect()
    }

    /// Whether a comment or review shows that the bot reviews the pull
    /// request.
    pub fn takes_part(&self, body: &str) -> bool {
        self.took_part.as_ref().is_none_or(|c| c.matches(body))
    }

    /// The result of a review that a comment, review or check reports.
    pub fn verdict(&self, place: ReportedIn, body: &str) -> Option<Verdict> {
        self.outcome.iter().find_map(|rule| rule.read(place, body))
    }
}

pub(crate) fn strip_bot_suffix(login: &str) -> &str {
    login.strip_suffix("[bot]").unwrap_or(login)
}

/// The configured bots.
#[derive(Debug, Clone, Copy)]
pub struct Bots<'a> {
    specs: &'a BTreeMap<String, BotSpec>,
}

impl<'a> Bots<'a> {
    pub fn new(specs: &'a BTreeMap<String, BotSpec>) -> Self {
        Self { specs }
    }

    /// The enabled bot that posts as `login`, with its name.
    pub fn identify(&self, login: &str) -> Option<(&'a str, &'a BotSpec)> {
        self.specs
            .iter()
            .find(|(_, spec)| spec.enabled && spec.has_login(login))
            .map(|(name, spec)| (name.as_str(), spec))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn specs() -> BTreeMap<String, BotSpec> {
        DEFAULTS
            .iter()
            .map(|(name, text)| {
                let spec = toml::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
                ((*name).to_owned(), spec)
            })
            .collect()
    }

    #[test]
    fn identifies_bots_by_any_login_form() {
        let specs = specs();
        let bots = Bots::new(&specs);
        for (login, name) in [
            ("chatgpt-codex-connector[bot]", "codex"),
            ("chatgpt-codex-connector", "codex"),
            ("Copilot", "copilot"),
            ("copilot-pull-request-reviewer", "copilot"),
            ("copilot-pull-request-reviewer[bot]", "copilot"),
            ("CodeRabbitAI[bot]", "coderabbit"),
            ("sourcery-ai", "sourcery"),
        ] {
            assert_eq!(bots.identify(login).map(|(n, _)| n), Some(name), "{login}");
        }
        assert!(bots.identify("octocat").is_none());
    }

    #[test]
    fn disabled_bots_are_ignored() {
        let mut specs = specs();
        specs.get_mut("codex").unwrap().enabled = false;
        assert!(
            Bots::new(&specs)
                .identify("chatgpt-codex-connector[bot]")
                .is_none()
        );
    }

    #[test]
    fn classifies_issue_comments() {
        let specs = specs();
        let codex = &specs["codex"];
        assert_eq!(
            codex.classify_issue_comment("Codex Review: Didn't find any major issues. Nice!"),
            CommentKind::NotFinding
        );
        assert_eq!(
            codex.classify_issue_comment("The parser drops the last line."),
            CommentKind::Finding
        );
        let bare: BotSpec = toml::from_str(r#"logins = ["x[bot]"]"#).unwrap();
        assert!(bare.enabled);
        assert_eq!(
            bare.classify_issue_comment("anything"),
            CommentKind::Finding
        );
    }
}
