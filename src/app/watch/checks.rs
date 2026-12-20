//! The checks `rlp watch` reports.

use std::collections::BTreeMap;

use anyhow::Result;

use super::{Event, Seen};
use crate::forge::Check;

/// How many polls an otherwise ready pull request waits for the new run of a
/// check that was run again. GitHub starts a job only when the jobs it needs
/// are done, seconds later. A check may also come back under another name,
/// so the wait has to end.
const MAX_HOLD: u32 = 4;

/// Reports the checks that changed: `failed` are those that did not pass,
/// `passed` those that did. A check that no longer fails is reported with
/// the check that took its place: itself once it passed, or the check of
/// the same name a rerun started, whose own line says how it stands. Until
/// there is one, nothing is known about it: it is kept and not reported.
pub(super) fn report(
    failed: Vec<Check>,
    passed: &[Check],
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<()> {
    let checks: BTreeMap<_, Check> = failed
        .into_iter()
        .map(|c| ((c.name.clone(), c.url.clone()), c))
        .collect();
    for (key, check) in &checks {
        if seen.checks.get(key).map(|c| c.state) != Some(check.state) {
            emit(&Event::Check(check.clone()))?;
        }
    }
    let known = |name: &str| {
        let mut names = checks.values().chain(passed).map(|c| c.name.as_str());
        names.any(|n| n == name)
    };
    let (gone, awaited): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut seen.checks)
        .into_iter()
        .filter(|(key, _)| !checks.contains_key(key))
        .partition(|((name, _), _)| known(name));
    for check in crate::app::rerun::passed_in_place(gone.values(), &checks, passed) {
        emit(&Event::Check(check))?;
    }
    seen.awaited = awaited.len();
    seen.checks = checks;
    seen.checks.extend(awaited);
    Ok(())
}

/// Whether a pull request that is `ready` by what GitHub lists still waits
/// for the new run of a check that was run again.
pub(super) fn hold(ready: bool, seen: &mut Seen) -> bool {
    let hold = ready && seen.awaited > 0 && seen.held < MAX_HOLD;
    seen.held = if hold { seen.held + 1 } else { 0 };
    hold
}
