//! The checks `rlp watch` reports.

use std::collections::BTreeMap;

use anyhow::Result;

use super::{Event, Seen};
use crate::forge::Check;

/// Reports the checks that changed: `failed` are those that did not pass,
/// `passed` those that did. A check that no longer fails is reported with
/// the check that took its place: itself once it passed, or the check of
/// the same name a rerun started, whose own line says how it stands.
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
    let gone = seen
        .checks
        .iter()
        .filter(|(key, _)| !checks.contains_key(*key));
    for check in crate::app::rerun::passed_in_place(gone.map(|(_, c)| c), &checks, passed) {
        emit(&Event::Check(check))?;
    }
    seen.checks = checks;
    Ok(())
}
