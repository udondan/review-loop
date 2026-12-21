//! The review checks that are done although their bot came to no result: no
//! review is coming, so waiting for the bot is in vain.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};

use super::ready::BotReady;
use super::status::{Progress, Snapshot, Status};
use crate::bots::{BotSpec, Bots};
use crate::forge::{Check, CheckState};

/// How long after the check the result may still come: a bot may post it
/// right after its check is done.
const GRACE: SignedDuration = SignedDuration::from_mins(1);

/// When a check run completed; nothing for one that did not.
fn done_at(check: &Check) -> Option<Timestamp> {
    check.report.as_ref().map(|report| report.created_at)
}

/// A warning for each of `bots` the pull request waits for whose review
/// check passed without a result for the head. A failed check shows by
/// itself, and one that still runs may bring the result.
pub(super) fn results(
    specs: &BTreeMap<String, BotSpec>,
    snapshot: &Snapshot,
    status: &Status,
    bots: &[BotReady],
) -> Vec<String> {
    if !snapshot.pull.open {
        return Vec::new();
    }
    let claims = Bots::new(specs);
    let now = Timestamp::now();
    bots.iter()
        .filter(|bot| !bot.ready && matches!(bot.state, Progress::Waiting | Progress::Reviewing))
        .filter_map(|bot| {
            let own: Vec<&Check> = snapshot
                .checks
                .iter()
                .flatten()
                .filter(|c| claims.claimer(&c.name).is_some_and(|(b, _)| b == bot.bot))
                .collect();
            if own.iter().any(|c| c.state == CheckState::Pending) {
                return None;
            }
            let last = own.into_iter().max_by_key(|c| done_at(c))?;
            let done = done_at(last)?;
            // The bot may have shown since that it reviews the head.
            let since = status.bots.iter().find(|b| b.bot == bot.bot);
            let working = since.and_then(|b| b.at).is_some_and(|at| at > done);
            let missing =
                last.state == CheckState::Success && !working && now.duration_since(done) >= GRACE;
            missing.then(|| {
                format!(
                    "{}: check \"{}\" is done, but there is no result for {}",
                    bot.bot, last.name, status.head
                )
            })
        })
        .collect()
}
