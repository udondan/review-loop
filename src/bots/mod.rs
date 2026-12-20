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

use crate::forge::Comment;

pub use condition::{Condition, Pattern};
pub use outcome::{Outcome, ReportedIn, State, Verdict, Working};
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
    /// The numeric IDs of the bot's accounts. A login can look like the
    /// bot's without being it: where the service tells the ID of the
    /// author, only these count. Empty: the login decides.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// The comments and reviews that show that the bot reviews the pull
    /// request, for an app that also comments for other reasons. A comment
    /// that reports a result always does. Default: every comment.
    pub took_part: Option<Condition>,
    #[serde(default)]
    pub issue_comments: IssueComments,
    /// Comments with several findings and how to take them apart.
    #[serde(default)]
    pub split: Vec<Split>,
    /// The names of check runs that report for the bot although another
    /// app runs them, such as the job of a workflow that runs the bot in
    /// GitHub Actions. While such a check runs, the bot reviews; a run that
    /// ends as skipped means that the bot declined to review the commit.
    #[serde(default)]
    pub checks: Vec<String>,
    /// The comments, reviews and checks that report what a review came to.
    #[serde(default)]
    pub outcome: Vec<Outcome>,
    /// The comments, reviews and running checks that show that a review is
    /// under way.
    #[serde(default)]
    pub working: Vec<Working>,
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
    /// How many reviews of the pull request, one per commit that came to
    /// `clean` or `findings`, the bot gets at most. Then it is no longer
    /// asked, and the pull request is ready for it once none of its review
    /// threads is open. At least 1. Default: no limit.
    #[serde(default, deserialize_with = "limit")]
    pub max_reviews: Option<u32>,
    /// What a review the bot declined for the head means.
    #[serde(default)]
    pub on_declined: OnDeclined,
    /// Whether a result for an earlier commit of the pull request counts for
    /// the head when both change the same, each compared with its merge
    /// base with the base branch, apart from shifted line numbers; for
    /// example after a rebase without conflicts.
    #[serde(default = "enabled")]
    pub same_changes: bool,
    /// Whether pull requests from forks wait for the bot: one that reviews
    /// through a workflow with secrets can't review them.
    #[serde(default)]
    pub waive_forks: bool,
}

impl Default for Ready {
    fn default() -> Self {
        Self {
            required: None,
            clean_streak: one(),
            max_reviews: None,
            on_declined: OnDeclined::default(),
            same_changes: true,
            waive_forks: false,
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

/// A `max_reviews` of at least 1.
fn limit<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    let n = u32::deserialize(deserializer)?;
    if n == 0 {
        return Err(serde::de::Error::custom(NO_REVIEWS));
    }
    Ok(Some(n))
}

/// Why a `max_reviews` of 0 is refused.
pub const NO_REVIEWS: &str =
    "max_reviews must be at least 1; to switch a bot off, use `rlp bots off`";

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

    /// Whether the account with `login` and, if known, the ID `id` is the
    /// bot. Where both the ID and the bot's IDs are known, the ID decides,
    /// also after a rename; otherwise the login.
    pub fn is_account(&self, login: &str, id: Option<u64>) -> bool {
        match id {
            Some(id) if !self.ids.is_empty() => self.ids.contains(&id),
            _ => self.has_login(login),
        }
    }

    /// Whether an issue comment with `body` is a finding: not if a rule says
    /// so, nor if it only shows that a review is under way.
    pub fn classify_issue_comment(&self, body: &str) -> CommentKind {
        let not_finding = self
            .issue_comments
            .not_finding
            .as_ref()
            .is_some_and(|condition| condition.matches(body));
        if not_finding || self.is_working(ReportedIn::IssueComments, body) {
            CommentKind::NotFinding
        } else {
            CommentKind::Finding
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

    /// The result that the check run `name` of the bot reports with `body`,
    /// if it reports one. A check of the bot that another app runs and
    /// that was skipped reports that the bot declined to review.
    pub fn check_verdict(&self, name: &str, skipped: bool, body: &str) -> Option<Verdict> {
        if skipped && self.checks.iter().any(|c| c == name) {
            return Some(Verdict {
                state: State::Declined,
                commit: None,
                fallback: false,
                needs_finding: false,
            });
        }
        self.verdict(ReportedIn::Checks, body)
    }

    /// Whether the running check `name` of the bot shows with `body` that a
    /// review is under way, as every check that another app runs for it
    /// does.
    pub fn is_working_check(&self, name: &str, body: &str) -> bool {
        self.checks.iter().any(|c| c == name) || self.is_working(ReportedIn::Checks, body)
    }

    /// Whether a comment, review or running check shows that a review is
    /// under way.
    pub fn is_working(&self, place: ReportedIn, body: &str) -> bool {
        self.working(place, body).is_some()
    }

    /// Whether a comment, review or running check shows that a review is
    /// under way: then with the commit under review, if it names it.
    pub fn working(&self, place: ReportedIn, body: &str) -> Option<Option<String>> {
        self.working.iter().find_map(|rule| rule.read(place, body))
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

    /// The enabled bot that is the account with `login` and, if known, the
    /// ID `id`, with its name.
    pub fn identify(&self, login: &str, id: Option<u64>) -> Option<(&'a str, &'a BotSpec)> {
        self.specs
            .iter()
            .find(|(_, spec)| spec.enabled && spec.is_account(login, id))
            .map(|(name, spec)| (name.as_str(), spec))
    }

    /// The enabled bot that claims the check run `name` of another app,
    /// with its name.
    pub fn claimer(&self, name: &str) -> Option<(&'a str, &'a BotSpec)> {
        self.specs
            .iter()
            .find(|(_, spec)| spec.enabled && spec.checks.iter().any(|c| c == name))
            .map(|(name, spec)| (name.as_str(), spec))
    }

    /// The bot that wrote `comment`, with its name. A comment that someone
    /// else changed last is no longer the bot's.
    pub fn author(&self, comment: &Comment) -> Option<(&'a str, &'a BotSpec)> {
        if comment.edited_by_other {
            return None;
        }
        self.identify(comment.author.as_deref()?, comment.author_id)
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
            assert_eq!(
                bots.identify(login, None).map(|(n, _)| n),
                Some(name),
                "{login}"
            );
        }
        assert!(bots.identify("octocat", None).is_none());
    }

    #[test]
    fn identifies_bots_by_id_where_it_is_known() {
        let specs = specs();
        let bots = Bots::new(&specs);
        let codex = |id| bots.identify("chatgpt-codex-connector", id).map(|(n, _)| n);
        assert_eq!(codex(Some(199_175_422)), Some("codex"));
        assert_eq!(codex(None), Some("codex"));
        // A user whose login looks like the bot's.
        assert_eq!(codex(Some(1)), None);
        // The bot after a rename.
        let renamed = bots.identify("codex-renamed", Some(199_175_422));
        assert_eq!(renamed.map(|(n, _)| n), Some("codex"));
        // An adapter without IDs goes by the login.
        assert_eq!(
            specs["sourcery"].classify_issue_comment(SOURCERY_OUT_OF_LINES),
            CommentKind::NotFinding
        );
        let bare: BotSpec = toml::from_str(r#"logins = ["x[bot]"]"#).unwrap();
        assert!(bare.is_account("x", Some(1)));
        assert!(!bare.is_account("y", None));
    }

    #[test]
    fn a_comment_someone_else_changed_is_not_the_bots() {
        let specs = specs();
        let bots = Bots::new(&specs);
        let at = jiff::Timestamp::UNIX_EPOCH;
        let mut comment = Comment {
            id: 1,
            author: Some("chatgpt-codex-connector[bot]".into()),
            author_id: Some(199_175_422),
            edited_by_other: false,
            body: String::new(),
            url: String::new(),
            created_at: at,
            updated_at: at,
            commit: None,
        };
        assert_eq!(bots.author(&comment).map(|(n, _)| n), Some("codex"));
        comment.edited_by_other = true;
        assert!(bots.author(&comment).is_none());
        comment.edited_by_other = false;
        comment.author = None;
        assert!(bots.author(&comment).is_none());
    }

    #[test]
    fn disabled_bots_are_ignored() {
        let mut specs = specs();
        specs.get_mut("codex").unwrap().enabled = false;
        assert!(
            Bots::new(&specs)
                .identify("chatgpt-codex-connector[bot]", None)
                .is_none()
        );
    }

    const SOURCERY_OUT_OF_LINES: &str = "Sorry @octo, Sourcery didn't review this pull request. \
        It needs 614 reviewed lines and this account has 303 left of the 40,000 included in its trial.";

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
        assert_eq!(
            specs["sourcery"].classify_issue_comment(SOURCERY_OUT_OF_LINES),
            CommentKind::NotFinding
        );
        let bare: BotSpec = toml::from_str(r#"logins = ["x[bot]"]"#).unwrap();
        assert!(bare.enabled);
        assert_eq!(
            bare.classify_issue_comment("anything"),
            CommentKind::Finding
        );
    }
}
