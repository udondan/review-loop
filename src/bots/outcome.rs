//! What the reviews of a bot come to, read from its comments, reviews and
//! checks.

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::Condition;

/// What a review of a bot came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The bot found nothing.
    Clean,
    /// The bot found something.
    Findings,
    /// The bot is out of quota or over a usage limit.
    Quota,
    /// The review failed.
    Error,
    /// The bot would not review the pull request, for example because it is
    /// too large.
    Declined,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Findings => "findings",
            Self::Quota => "quota",
            Self::Error => "error",
            Self::Declined => "declined",
        }
    }
}

/// Where a bot reports the result of a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportedIn {
    /// The body of a review.
    Reviews,
    /// A comment on the conversation of the pull request.
    IssueComments,
    /// A check run of the head: its name, title and summary, on one line
    /// each. Results come from completed runs, a review that is under way
    /// ([`Working`]) from runs that are not.
    Checks,
}

/// A comment, review or check of a bot that reports the result of a review.
/// The first rule whose `in` and `when` fit a comment decides its state; a
/// comment no rule fits is no result, such as a quick first pass or a reply.
/// `commit` finds the reviewed commit, or the start of its SHA, in the group
/// `commit`; without it, a review counts for the commit it was made on and a
/// comment for the head it was posted after.
///
/// ```toml
/// [[outcome]]
/// in = "issue_comments"
/// when = { body_regex = "Didn't find any major issues" }
/// state = "clean"
/// commit = 'Reviewed commit: `(?P<commit>[0-9a-f]+)`'
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    #[serde(rename = "in")]
    pub place: ReportedIn,
    pub when: Condition,
    pub state: State,
    pub commit: Option<CommitPattern>,
    /// Set to true if the result only counts while the bot has no other
    /// `clean` or `findings` for the head, such as a check that only says
    /// that the review is over.
    #[serde(default)]
    pub fallback: bool,
    /// Set to true for a comment with the state `findings` whose findings
    /// are review threads on the reviewed commit. If the bot has none there,
    /// the comment itself is a finding that needs an answer.
    #[serde(default)]
    pub needs_finding: bool,
}

/// A comment, review or check run that shows that the bot reviews the head,
/// before its result comes. A comment counts from when it was last changed,
/// as the bot edits it into its result later. `commit` finds the commit
/// under review, as for an [`Outcome`]; it then counts only for that commit.
///
/// ```toml
/// [[working]]
/// in = "checks"
/// when = { body_regex = '^My Review\nReview in progress' }
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Working {
    #[serde(rename = "in")]
    pub place: ReportedIn,
    pub when: Condition,
    pub commit: Option<CommitPattern>,
}

impl Working {
    /// Whether `body` shows by this rule that the review is under way: then
    /// with the commit under review, if the comment names it.
    pub fn read(&self, place: ReportedIn, body: &str) -> Option<Option<String>> {
        (self.place == place && self.when.matches(body))
            .then(|| self.commit.as_ref().and_then(|pattern| pattern.find(body)))
    }
}

/// The expression that finds the reviewed commit: it must have a group
/// `commit`, or no result would name one.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct CommitPattern(Regex);

impl TryFrom<String> for CommitPattern {
    type Error = String;

    fn try_from(source: String) -> Result<Self, Self::Error> {
        let regex = Regex::new(&source).map_err(|e| e.to_string())?;
        if regex.capture_names().flatten().any(|name| name == "commit") {
            Ok(Self(regex))
        } else {
            Err(format!("{source:?} has no group `commit`"))
        }
    }
}

impl CommitPattern {
    /// The commit, or the start of its SHA, that `body` names.
    fn find(&self, body: &str) -> Option<String> {
        let caps = self.0.captures(body)?;
        caps.name("commit").map(|m| m.as_str().to_owned())
    }
}

/// The result a comment reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub state: State,
    /// The reviewed commit or the start of its SHA, if the comment names it.
    pub commit: Option<String>,
    /// Whether it only counts without another `clean` or `findings`.
    pub fallback: bool,
    /// Whether it is a finding itself without a review thread of the bot on
    /// the reviewed commit.
    pub needs_finding: bool,
}

impl Outcome {
    /// The result `body` reports by this rule, if it fits.
    pub fn read(&self, place: ReportedIn, body: &str) -> Option<Verdict> {
        (self.place == place && self.when.matches(body)).then(|| Verdict {
            state: self.state,
            commit: self.commit.as_ref().and_then(|pattern| pattern.find(body)),
            fallback: self.fallback,
            needs_finding: self.needs_finding && self.state == State::Findings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(text: &str) -> Outcome {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn reads_the_state_and_commit() {
        let rule = outcome(
            "in = \"issue_comments\"\nwhen = { body_regex = \"fine\" }\nstate = \"clean\"\n\
             commit = 'commit (?P<commit>[0-9a-f]+)'",
        );
        assert_eq!(
            rule.read(ReportedIn::IssueComments, "All fine, commit abc123."),
            Some(Verdict {
                state: State::Clean,
                commit: Some("abc123".into()),
                fallback: false,
                needs_finding: false,
            })
        );
        assert_eq!(
            rule.read(ReportedIn::IssueComments, "All fine.")
                .unwrap()
                .commit,
            None
        );
        assert_eq!(rule.read(ReportedIn::Reviews, "All fine."), None);
        assert_eq!(rule.read(ReportedIn::IssueComments, "Broken."), None);
        let rule = outcome("in = \"reviews\"\nwhen = { body_regex = \"x\" }\nstate = \"quota\"");
        assert_eq!(
            toml::from_str::<Outcome>(
                "in = \"reviews\"\nwhen = { body_regex = \"x\" }\nstate = \"quota\"\ncommit = 'c ([0-9a-f]+)'"
            )
            .unwrap_err()
            .message(),
            "\"c ([0-9a-f]+)\" has no group `commit`"
        );
        assert!(
            toml::from_str::<Outcome>(
                "in = \"reviews\"\nwhen = { body_regex = \"x\" }\nstate = \"quota\"\ncommit = '('"
            )
            .is_err()
        );
        assert_eq!(rule.read(ReportedIn::Reviews, "x").unwrap().commit, None);
        for (state, text) in [
            (State::Clean, "clean"),
            (State::Findings, "findings"),
            (State::Quota, "quota"),
            (State::Error, "error"),
        ] {
            assert_eq!(state.as_str(), text);
        }
    }
}
