//! What became of the checks that no longer fail, as a check run again
//! leaves the checks of the head and its new run takes its place.

use std::collections::BTreeMap;

use crate::forge::{Check, CheckState};

/// The checks to report for those `gone` from the checks that do not pass:
/// each one's own run if it passed, else nothing while a check of its name
/// still runs or fails in `failing` (that one reports itself), else a check
/// of its name in `passed`, with its link, else itself as passed. Each
/// check of `passed` stands for one check only, its own first.
pub(super) fn passed_in_place<'a>(
    gone: impl Iterator<Item = &'a Check>,
    failing: &BTreeMap<(String, Option<String>), Check>,
    passed: &[Check],
) -> Vec<Check> {
    let gone: Vec<&Check> = gone.collect();
    let mut left: Vec<&Check> = passed.iter().collect();
    let own: Vec<Option<&Check>> = gone
        .iter()
        .map(|c| take(&mut left, |p| p.name == c.name && p.url == c.url))
        .collect();
    let mut shown = Vec::new();
    for (check, own) in gone.into_iter().zip(own) {
        if own.is_none() && failing.keys().any(|(name, _)| *name == check.name) {
            continue;
        }
        let now = own.or_else(|| take(&mut left, |p| p.name == check.name));
        shown.push(now.cloned().unwrap_or_else(|| Check {
            state: CheckState::Success,
            ..check.clone()
        }));
    }
    shown
}

/// Takes the first check of `left` that is `same`.
fn take<'a>(left: &mut Vec<&'a Check>, same: impl Fn(&Check) -> bool) -> Option<&'a Check> {
    let i = left.iter().position(|c| same(c))?;
    Some(left.remove(i))
}
