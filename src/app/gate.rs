//! The readiness of a pull request as a commit status of its head, for a
//! required status check. Each run is short: it writes what it sees and
//! never waits.

use anyhow::{Result, bail};
use jiff::Timestamp;
use serde::Serialize;

use std::collections::BTreeMap;

use super::Ctx;
use super::ready::{self, Readiness};
use super::request::{self, Asked};
use super::status::Progress;
use crate::bots::State;
use crate::forge::{CheckState, CommitStatus, Forge, OpenPull};

/// The context of the status by default; `{base}` is the base branch.
pub const DEFAULT_CONTEXT: &str = "review-loop/ready ({base})";

/// The longest description GitHub keeps.
const MAX_DESCRIPTION: usize = 140;

/// What `gate` does, beyond the configuration.
#[derive(Debug)]
pub struct Options<'a> {
    /// The bots, streaks and waivers, as for `ready`.
    pub ready: ready::Options<'a>,
    /// The context of the status; `{base}` is the base branch.
    pub context: &'a str,
    /// The link of the status.
    pub target_url: Option<&'a str>,
    /// Whether to only say what the status would be.
    pub dry_run: bool,
    /// Whether to ask the required bots that are not done with the head for
    /// a review, as `request` does.
    pub request: bool,
    /// The base branch the configuration came from, if it did: the gate
    /// fails if the pull request has another one by now.
    pub base: Option<&'a str>,
}

/// What a run of the gate came to.
#[derive(Debug, Serialize)]
pub struct Gate {
    pub outcome: Outcome,
    /// The commit the status is about.
    pub sha: String,
    /// The status; `None` for a closed pull request.
    pub status: Option<CommitStatus>,
    pub readiness: Option<Readiness>,
    /// The bots asked for a review, with `request`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requested: Vec<Asked>,
}

/// What happened to the status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Written,
    /// The commit already has this status.
    Unchanged,
    /// A later run wrote the status while this one was reading.
    Stale,
    DryRun,
    /// The pull request is closed; nothing to gate.
    Closed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Written => "written",
            Self::Unchanged => "unchanged",
            Self::Stale => "stale",
            Self::DryRun => "dry_run",
            Self::Closed => "closed",
        }
    }
}

/// Sets the status of the head of the pull request to its readiness.
pub async fn gate<F: Forge>(ctx: &Ctx<'_, F>, options: &Options<'_>) -> Result<Gate> {
    let started = Timestamp::now();
    let pull = ctx.forge.pull(ctx.pr).await?;
    if !pull.open {
        return Ok(Gate {
            outcome: Outcome::Closed,
            sha: pull.head,
            status: None,
            readiness: None,
            requested: Vec::new(),
        });
    }
    if let Some(base) = options.base
        && base != pull.base
    {
        bail!(
            "the base of {} changed from {base} to {}; run the gate again",
            ctx.pr,
            pull.base
        );
    }
    let labels = trusted_labels(ctx, &pull.labels).await?;
    let readiness = ready::ready(
        ctx,
        &ready::Options {
            trusted_labels: Some(&labels),
            // Branch protection requires the checks; the gate is one of them.
            ignore_checks: true,
            ..options.ready
        },
    )
    .await?;
    let sha = readiness.head.clone();
    // A context without the base is shared by the pull requests to every base.
    let per_base = options.context.contains("{base}");
    let twins: Vec<OpenPull> = ctx
        .forge
        .open_pulls_at(ctx.pr, per_base.then_some(pull.base.as_str()), &sha)
        .await?
        .into_iter()
        .filter(|p| p.number != ctx.pr.number() && (!per_base || p.base == pull.base))
        .collect();
    let (state, description) = verdict(&readiness, ctx.pr.number(), &twins);
    let status = CommitStatus {
        context: options.context.replace("{base}", &pull.base),
        state,
        description: shorten(&description),
        target_url: options.target_url.map(str::to_owned),
    };
    let outcome = if options.dry_run {
        Outcome::DryRun
    } else {
        let latest = ctx
            .forge
            .statuses(ctx.pr, &sha)
            .await?
            .into_iter()
            .filter(|(s, _)| s.context == status.context)
            .max_by_key(|(_, at)| *at);
        match latest {
            Some((_, at)) if at > started => Outcome::Stale,
            // The link differs from run to run; comparing it would write a status
            // on every run and soon reach GitHub's limit of statuses per commit.
            Some((latest, _))
                if latest.state == status.state && latest.description == status.description =>
            {
                Outcome::Unchanged
            }
            _ => {
                ctx.forge.set_status(ctx.pr, &sha, &status).await?;
                Outcome::Written
            }
        }
    };
    let waiting: Vec<String> = readiness
        .bots
        .iter()
        .filter(|b| !b.ready && !b.waived)
        .map(|b| b.bot.clone())
        .collect();
    let requested = if options.request && !waiting.is_empty() {
        request::request_except(
            ctx,
            (
                &waiting,
                options.ready.clean_streak,
                options.ready.max_reviews,
            ),
            &BTreeMap::new(),
            options.dry_run,
        )
        .await?
    } else {
        Vec::new()
    };
    Ok(Gate {
        outcome,
        sha,
        status: Some(status),
        readiness: Some(readiness),
        requested,
    })
}

/// The waive labels of the pull request that someone with write access
/// added last. Anyone who can triage could add the others.
async fn trusted_labels<F: Forge>(ctx: &Ctx<'_, F>, labels: &[String]) -> Result<Vec<String>> {
    let mut trusted = Vec::new();
    for label in labels {
        let waives = ctx.config.bots.keys().any(|bot| {
            ctx.config
                .ready
                .waived_by_label(std::slice::from_ref(label), bot)
        });
        if !waives {
            continue;
        }
        if let Some(login) = ctx.forge.label_added_by(ctx.pr, label).await?
            && ctx.forge.may_write(ctx.pr, &login).await?
        {
            trusted.push(label.clone());
        }
    }
    Ok(trusted)
}

/// What blocks the merge on the side of the base branch, if anything.
fn blocked(readiness: &Readiness) -> Option<&'static str> {
    if readiness.conflict {
        Some("Merge conflict")
    } else if readiness.behind {
        Some("Behind its base branch")
    } else {
        None
    }
}

/// The state of the status and what it says.
fn verdict(readiness: &Readiness, number: u64, twins: &[OpenPull]) -> (CheckState, String) {
    let declined: Vec<&str> = readiness
        .bots
        .iter()
        .filter(|b| !b.waived && !b.ready && b.state == Progress::Done(State::Declined))
        .map(|b| b.bot.as_str())
        .collect();
    // The status is the twin's as well, so it says nothing about either.
    // Every twin writes the same text, or their runs would replace each
    // other's status on every run.
    if !twins.is_empty() {
        let mut numbers: Vec<u64> = twins.iter().map(|t| t.number).collect();
        numbers.push(number);
        numbers.sort_unstable();
        numbers.dedup();
        let numbers: Vec<String> = numbers.iter().map(|n| format!("#{n}")).collect();
        let text = format!(
            "{} have the same head; one status can't tell them apart",
            numbers.join(", ")
        );
        return (CheckState::Pending, text);
    }
    if !declined.is_empty() {
        let text = format!("Declined to review: {}", declined.join(", "));
        return (CheckState::Failure, text);
    }
    // A conflict or a base it lags behind blocks the merge whatever else is
    // still open.
    if let Some(text) = blocked(readiness) {
        return (CheckState::Pending, text.to_owned());
    }
    if readiness.ready {
        return (CheckState::Success, "Every required bot is done".to_owned());
    }
    if readiness.bots.is_empty() {
        return (CheckState::Pending, "No bot has reviewed it yet".to_owned());
    }
    let mut parts: Vec<String> = Vec::new();
    let waiting: Vec<String> = readiness
        .bots
        .iter()
        .filter(|b| !b.ready)
        .map(|b| format!("{} ({}/{})", b.bot, b.passes, b.needed))
        .collect();
    if !waiting.is_empty() {
        parts.push(format!("Waiting for {}", waiting.join(", ")));
    }
    match readiness.open_threads.len() {
        0 => {}
        1 => parts.push("1 open thread".to_owned()),
        n => parts.push(format!("{n} open threads")),
    }
    (CheckState::Pending, parts.join("; "))
}

/// `text`, cut to what GitHub keeps.
fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_DESCRIPTION {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(MAX_DESCRIPTION - 1).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_descriptions_are_cut() {
        assert_eq!(shorten("short"), "short");
        let long = "x".repeat(200);
        let short = shorten(&long);
        assert_eq!(short.chars().count(), MAX_DESCRIPTION);
        assert!(short.ends_with('…'));
    }
}
