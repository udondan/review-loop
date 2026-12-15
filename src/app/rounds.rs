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

/// The result that counts for a review: the latest, except that a fallback
/// never beats a `clean` or `findings` result that is no fallback.
#[derive(Clone, Copy)]
struct Result {
    state: State,
    fallback: bool,
    at: Timestamp,
}

impl Result {
    fn beats(&self, other: &Self) -> bool {
        let real = if self.fallback { other } else { self };
        if self.fallback != other.fallback && matches!(real.state, State::Clean | State::Findings) {
            return !self.fallback;
        }
        self.at >= other.at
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
    let checks = checks.filter_map(|c| Some((ReportedIn::Checks, c.report.as_ref()?)));
    let mut reviewed: BTreeMap<(&str, Of), Result> = BTreeMap::new();
    for (place, comment) in comments.chain(reviews).chain(checks) {
        let Some((name, spec)) = bots.author(comment) else {
            continue;
        };
        let Some(verdict) = spec.verdict(place, &comment.body) else {
            continue;
        };
        let new = Result {
            state: verdict.state,
            fallback: verdict.fallback,
            at: at(comment, verdict.commit.is_some()),
        };
        let of = match verdict.commit.or_else(|| comment.commit.clone()) {
            Some(commit) => Of::Commit(commit.chars().take(SHORT).collect()),
            None => Of::Comment(comment.id),
        };
        reviewed
            .entry((name, of))
            .and_modify(|old| {
                if new.beats(old) {
                    *old = new;
                }
            })
            .or_insert(new);
    }
    let mut rounds: BTreeMap<String, Rounds> = BTreeMap::new();
    for ((name, _), result) in reviewed {
        rounds.entry(name.to_owned()).or_default().add(result.state);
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

    fn result(state: State, fallback: bool, second: i64) -> Result {
        Result {
            state,
            fallback,
            at: Timestamp::from_second(second).unwrap(),
        }
    }

    #[test]
    fn a_fallback_never_beats_a_review_but_a_later_one_beats_a_failure() {
        let review = result(State::Findings, false, 1);
        let fallback = result(State::Clean, true, 2);
        assert!(!fallback.beats(&review));
        assert!(review.beats(&fallback));
        let failure = result(State::Error, false, 1);
        assert!(fallback.beats(&failure));
        assert!(!failure.beats(&fallback));
    }
}
