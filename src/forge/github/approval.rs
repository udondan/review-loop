//! The checks whose workflow run waits for approval, as the runs of a pull
//! request from a fork do. Such a run has no jobs, so GitHub lists no check
//! run for it, but no longer counts what an earlier run of the workflow
//! reported.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::Deserialize;

use super::{GitHub, readable};
use crate::forge::{Check, CheckState};
use crate::pr_ref::PrRef;

/// A page of the workflow runs of a commit.
#[derive(Deserialize)]
struct Runs {
    workflow_runs: Vec<Run>,
}

/// A run of a workflow.
#[derive(Deserialize)]
struct Run {
    /// A later run has a higher one.
    id: u64,
    workflow_id: u64,
    check_suite_id: u64,
    conclusion: Option<String>,
    html_url: String,
}

/// A page of the check runs of a commit.
#[derive(Deserialize)]
struct Reported {
    check_runs: Vec<Report>,
}

/// A check run, as far as it tells which workflow run it is of.
#[derive(Deserialize)]
struct Report {
    name: String,
    check_suite: Option<Suite>,
}

#[derive(Deserialize)]
struct Suite {
    id: u64,
}

/// The checks of the commit `sha` that wait for approval; none if the token
/// may not read the workflow runs.
pub(super) async fn read(github: &GitHub, pr: &PrRef, sha: &str) -> Result<Vec<Check>> {
    let repo = format!("repos/{}/{}", pr.owner(), pr.repo());
    let what = format!("read the workflow runs of {sha}");
    let runs = format!("{repo}/actions/runs?head_sha={sha}");
    // Mostly none waits, and then this is all it takes.
    let any = format!("{runs}&status=action_required&per_page=1");
    let any = readable(github.get_optional::<Runs>(&any, &what).await)?.flatten();
    if any.is_none_or(|page| page.workflow_runs.is_empty()) {
        return Ok(Vec::new());
    }
    let runs = github
        .pages_in(&runs, &what, |p: Runs| p.workflow_runs)
        .await?;
    let what = format!("read the checks of {sha}");
    let path = format!("{repo}/commits/{sha}/check-runs");
    let reported = github
        .pages_in(&path, &what, |p: Reported| p.check_runs)
        .await?;
    Ok(waiting(&runs, reported))
}

/// The checks that wait for approval: those `reported` by any of `runs`
/// whose workflow has a newest run that waits. They are pending, with the
/// page of that run.
fn waiting(runs: &[Run], reported: Vec<Report>) -> Vec<Check> {
    let mut sorted: Vec<&Run> = runs.iter().collect();
    sorted.sort_unstable_by_key(|run| run.id);
    // The last one of a workflow stays.
    let newest: BTreeMap<u64, &Run> = sorted
        .into_iter()
        .map(|run| (run.workflow_id, run))
        .collect();
    let by_suite: BTreeMap<u64, &Run> = runs
        .iter()
        .map(|run| (run.check_suite_id, newest[&run.workflow_id]))
        .filter(|(_, run)| run.conclusion.as_deref() == Some("action_required"))
        .collect();
    let found: BTreeSet<(String, &str)> = reported
        .into_iter()
        .filter_map(|report| {
            let run = by_suite.get(&report.check_suite?.id)?;
            Some((report.name, run.html_url.as_str()))
        })
        .collect();
    found
        .into_iter()
        .map(|(name, url)| Check {
            name,
            state: CheckState::Pending,
            url: Some(url.to_owned()),
            report: None,
            running: None,
            skipped: false,
            annotations: 0,
        })
        .collect()
}
