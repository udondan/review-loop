//! How long `rlp watch` waits between two polls: less once the end is near.

use std::time::Duration;

use futures_util::FutureExt;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::Options;
use crate::app::ready::Readiness;
use crate::forge::CheckState;

/// How long to wait after a wake-up: several check suites tend to finish
/// together, and one poll is enough for all of them.
const SETTLE: Duration = Duration::from_secs(2);

/// Waits for `time`, but not past the `deadline`, and not much longer than
/// until `wake` wakes it up; returns whether there is time left.
pub(super) async fn pause(
    time: Duration,
    deadline: Option<Instant>,
    wake: Option<&Notify>,
) -> bool {
    let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
    let time = left.map_or(time, |left| left.min(time));
    match wake {
        Some(wake) => tokio::select! {
            () = tokio::time::sleep(time) => {}
            () = wake.notified() => {
                tokio::time::sleep(SETTLE.min(time)).await;
                // What woke it up meanwhile is seen by the same poll.
                let _ = wake.notified().now_or_never();
            }
        },
        None => tokio::time::sleep(time).await,
    }
    deadline.is_none_or(|d| Instant::now() < d)
}

/// How many checks and reviews the pull request still waits for: the
/// pending checks and the bots that are not done with the head. `None` when
/// it waits for the agent instead: an open finding or review thread, a
/// failed check, a conflict, or a base it is behind. `claimer` names the
/// bot that reports in a check, so a bot that reviews in a check counts once.
pub(super) fn outstanding(
    readiness: &Readiness,
    claimer: impl Fn(&str) -> Option<String>,
) -> Option<usize> {
    let failed = readiness
        .checks
        .iter()
        .any(|c| c.state == CheckState::Failure);
    if failed || !readiness.open_threads.is_empty() || readiness.conflict || readiness.behind {
        return None;
    }
    let waiting: Vec<&str> = readiness
        .bots
        .iter()
        .filter(|b| !b.ready)
        .map(|b| b.bot.as_str())
        .collect();
    let checks = readiness
        .checks
        .iter()
        .filter(|c| c.state == CheckState::Pending)
        .filter(|c| claimer(&c.name).is_none_or(|bot| !waiting.contains(&bot.as_str())))
        .count();
    Some(checks + waiting.len())
}

/// The time until the next poll: `settle_interval` while at most one check
/// or review is outstanding, so the end is seen soon, else `interval`.
pub(super) fn next_interval(options: &Options<'_>, outstanding: Option<usize>) -> Duration {
    match outstanding {
        Some(n) if n <= 1 => options.settle_interval.min(options.interval),
        _ => options.interval,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ready::{self, BotReady};
    use crate::app::status::{OpenThread, Progress};
    use crate::bots::State;
    use crate::config::EventsChoice;
    use crate::forge::Check;

    fn check(state: CheckState) -> Check {
        Check {
            name: "test".to_owned(),
            state,
            url: None,
            report: None,
            running: None,
            skipped: false,
            annotations: 0,
        }
    }

    fn bot(ready: bool) -> BotReady {
        BotReady {
            bot: "codex".to_owned(),
            ready,
            waived: false,
            state: if ready {
                Progress::Done(State::Clean)
            } else {
                Progress::Reviewing
            },
            passes: u32::from(ready),
            needed: 1,
            url: None,
            commit: None,
            reviews: None,
            max_reviews: None,
        }
    }

    fn readiness(checks: &[CheckState], bots: &[bool]) -> Readiness {
        Readiness {
            title: String::new(),
            ready: false,
            head: "abc".to_owned(),
            bots: bots.iter().map(|&r| bot(r)).collect(),
            open_threads: Vec::new(),
            checks: checks.iter().map(|&s| check(s)).collect(),
            passed: Vec::new(),
            conflict: false,
            behind: false,
            updating: false,
            closed: false,
            merged: false,
            waiver: None,
            warnings: Vec::new(),
        }
    }

    use CheckState::{Failure, Pending};

    fn outstanding_of(readiness: &Readiness) -> Option<usize> {
        outstanding(readiness, |_| None)
    }

    #[test]
    fn counts_a_bot_that_reviews_in_a_check_once() {
        let mut one = readiness(&[Pending], &[false]);
        let claims = |name: &str| (name == "test").then(|| "codex".to_owned());
        assert_eq!(outstanding(&one, claims), Some(1));
        // Done, the bot no longer counts, and neither does its check.
        one.bots[0].ready = true;
        assert_eq!(outstanding(&one, claims), Some(1));
        let other = |_: &str| Some("claude".to_owned());
        assert_eq!(
            outstanding(&readiness(&[Pending], &[false]), other),
            Some(2)
        );
    }

    #[test]
    fn counts_pending_checks_and_bots_not_done() {
        assert_eq!(outstanding_of(&readiness(&[Pending], &[true])), Some(1));
        assert_eq!(outstanding_of(&readiness(&[], &[false, true])), Some(1));
        assert_eq!(outstanding_of(&readiness(&[Pending], &[false])), Some(2));
        assert_eq!(
            outstanding_of(&readiness(&[Pending, Pending], &[])),
            Some(2)
        );
        assert_eq!(outstanding_of(&readiness(&[], &[true])), Some(0));
    }

    #[test]
    fn counts_nothing_while_the_agent_has_to_act() {
        assert_eq!(outstanding_of(&readiness(&[Failure], &[true])), None);
        let mut thread = readiness(&[], &[true]);
        thread.open_threads.push(OpenThread {
            id: 1,
            bot: Some("codex".to_owned()),
            author: None,
            path: None,
            line: None,
            url: String::new(),
        });
        assert_eq!(outstanding_of(&thread), None);
        let mut conflict = readiness(&[], &[true]);
        conflict.conflict = true;
        assert_eq!(outstanding_of(&conflict), None);
        let mut behind = readiness(&[], &[true]);
        behind.behind = true;
        assert_eq!(outstanding_of(&behind), None);
    }

    #[test]
    fn polls_sooner_with_at_most_one_outstanding() {
        let options = Options {
            ready: ready::Options::default(),
            interval: Duration::from_secs(60),
            settle_interval: Duration::from_secs(15),
            timeout: None,
            request: false,
            dry_run: false,
            events: EventsChoice::Off,
        };
        let secs = |n| next_interval(&options, n).as_secs();
        assert_eq!(secs(Some(0)), 15);
        assert_eq!(secs(Some(1)), 15);
        assert_eq!(secs(Some(2)), 60);
        assert_eq!(secs(None), 60);
        let short = Options {
            interval: Duration::from_secs(5),
            ..options
        };
        assert_eq!(next_interval(&short, Some(1)).as_secs(), 5);
    }
}
