//! What each bot came to in every review of a pull request, not only in the
//! review of its head.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::Serialize;

use super::status::Snapshot;
use crate::bots::{BotSpec, Bots, ReportedIn, State};
use crate::forge::{Check, Comment};

/// How many reviews of a bot came to each result: one per commit it
/// reviewed, with the latest result for it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rounds {
    pub clean: u32,
    pub findings: u32,
    pub quota: u32,
    pub error: u32,
    pub declined: u32,
    /// 1 while the bot owes a result for the head, else 0.
    pub pending: u32,
}

impl Rounds {
    /// The reviews that came to `clean` or `findings`.
    pub fn passed(&self) -> u32 {
        self.clean + self.findings
    }

    /// The reviews that came to a result.
    pub fn done(&self) -> u32 {
        self.passed() + self.quota + self.error + self.declined
    }

    fn add(&mut self, state: State) {
        let count = match state {
            State::Clean => &mut self.clean,
            State::Findings => &mut self.findings,
            State::Quota => &mut self.quota,
            State::Error => &mut self.error,
            State::Declined => &mut self.declined,
        };
        *count += 1;
    }
}

/// What a review was of: a commit, by the start of its SHA, or, for a result
/// that names none, the comment that reports it.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Of {
    Commit(String),
    Comment(u64),
}

/// A result of a review.
#[derive(Clone, Copy)]
struct Result {
    state: State,
    at: Timestamp,
}

/// The results of one review: the latest, except that a fallback only counts
/// if no result that is none came to `clean` or `findings`.
#[derive(Default)]
struct Review {
    latest: Option<Result>,
    fallback: Option<Result>,
    passed: bool,
}

impl Review {
    fn add(&mut self, new: Result, fallback: bool) {
        let slot = if fallback {
            &mut self.fallback
        } else {
            self.passed |= matches!(new.state, State::Clean | State::Findings);
            &mut self.latest
        };
        if slot.is_none_or(|old| new.at >= old.at) {
            *slot = Some(new);
        }
    }

    /// What the review came to; it has at least one result.
    fn state(self) -> State {
        let latest = match (self.latest, self.fallback) {
            (Some(latest), Some(fallback)) if !self.passed && fallback.at >= latest.at => fallback,
            (Some(latest), _) => latest,
            (None, fallback) => fallback.expect("a review has a result"),
        };
        latest.state
    }
}

/// The SHAs that bots name are as short as seven characters.
const SHORT: usize = 7;

/// What each bot came to in the reviews of `snapshot`, and in the checks of
/// its earlier heads, `earlier`, by bot name.
pub fn rounds(
    specs: &BTreeMap<String, BotSpec>,
    snapshot: &Snapshot,
    earlier: &[Check],
) -> BTreeMap<String, Rounds> {
    let bots = Bots::new(specs);
    let comments = snapshot
        .comments
        .iter()
        .map(|c| (ReportedIn::IssueComments, c));
    let reviews = snapshot.reviews.iter().map(|c| (ReportedIn::Reviews, c));
    let checks = snapshot.checks.iter().flatten();
    let checks = checks.chain(&snapshot.earlier_checks).chain(earlier);
    let checks = checks.filter_map(|c| Some((ReportedIn::Checks, c.report.as_ref()?, Some(c))));
    let comments = comments.chain(reviews).map(|(place, c)| (place, c, None));
    let mut reviewed: BTreeMap<(&str, Of), Review> = BTreeMap::new();
    for (place, comment, check) in comments.chain(checks) {
        let Some((name, spec)) = bots.author(comment) else {
            continue;
        };
        let verdict = match check {
            Some(check) => spec.check_verdict(&check.name, check.skipped, &comment.body),
            None => spec.verdict(place, &comment.body),
        };
        let Some(verdict) = verdict else {
            continue;
        };
        let new = Result {
            state: verdict.state,
            at: at(comment, verdict.commit.is_some()),
        };
        let of = match verdict.commit.or_else(|| comment.commit.clone()) {
            Some(commit) => Of::Commit(commit.chars().take(SHORT).collect()),
            None => Of::Comment(comment.id),
        };
        reviewed
            .entry((name, of))
            .or_default()
            .add(new, verdict.fallback);
    }
    let mut rounds: BTreeMap<String, Rounds> = BTreeMap::new();
    for ((name, _), review) in reviewed {
        rounds
            .entry(name.to_owned())
            .or_default()
            .add(review.state());
    }
    rounds
}

/// When `comment` reported its result: a comment that names its commit is
/// edited for each review.
fn at(comment: &Comment, names_commit: bool) -> Timestamp {
    if names_commit {
        comment.updated_at
    } else {
        comment.created_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_result() {
        let mut rounds = Rounds::default();
        for state in [
            State::Clean,
            State::Findings,
            State::Quota,
            State::Error,
            State::Declined,
        ] {
            rounds.add(state);
        }
        assert_eq!((rounds.passed(), rounds.done()), (2, 5));
    }

    fn result(state: State, second: i64) -> Result {
        Result {
            state,
            at: Timestamp::from_second(second).unwrap(),
        }
    }

    fn settle(results: &[(State, bool, i64)]) -> State {
        let mut review = Review::default();
        for &(state, fallback, second) in results {
            review.add(result(state, second), fallback);
        }
        review.state()
    }

    #[test]
    fn a_fallback_counts_only_without_a_review() {
        use State::{Clean, Error, Findings, Quota};
        assert_eq!(settle(&[(Clean, true, 2), (Findings, false, 1)]), Findings);
        assert_eq!(settle(&[(Error, false, 1), (Clean, true, 2)]), Clean);
        assert_eq!(settle(&[(Clean, true, 1), (Error, false, 2)]), Error);
        assert_eq!(settle(&[(Clean, true, 1)]), Clean);
        assert_eq!(
            settle(&[(Quota, false, 2), (Findings, false, 1), (Clean, true, 3)]),
            Quota
        );
    }
}
