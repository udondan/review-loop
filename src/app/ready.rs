//! Whether a pull request is ready to merge: every required bot is done with
//! its head, no review thread is open, every check passed and it is open.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use serde::Serialize;

use super::Ctx;
use super::missing;
use super::rounds::rounds;
use super::selection::{Selection, select, updates_branches};
use super::status::{OpenThread, Progress, Snapshot, Status, summarize};
use crate::bots::{BotSpec, OnDeclined, Request, State};
use crate::forge::{BaseRules, Check, CheckState, Forge, Pull};
use crate::text::one_line;

/// Whether a pull request is ready to merge, and what it waits for.
#[derive(Debug, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the JSON output, not states of one machine"
)]
pub struct Readiness {
    pub ready: bool,
    /// The title of the pull request on one line, if known.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub head: String,
    /// The required bots, by name.
    pub bots: Vec<BotReady>,
    pub open_threads: Vec<OpenThread>,
    /// The checks that did not pass. A check the base branch requires that
    /// the head does not have yet is pending, without a URL; one whose newest
    /// workflow run waits for approval is pending, with the URL of the run.
    pub checks: Vec<Check>,
    /// The checks that passed, or were skipped.
    pub passed: Vec<Check>,
    /// Whether it conflicts with its base branch.
    pub conflict: bool,
    /// Whether it lacks commits of its base branch that the base requires
    /// before a merge.
    pub behind: bool,
    /// Whether it is behind, and the repository brings it up to date by
    /// itself (`ready.updates_branches`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub updating: bool,
    /// Whether it is closed or merged.
    pub closed: bool,
    /// Whether it is merged.
    pub merged: bool,
    /// Why it waits for no bot, by its author or branch: `author <login>`
    /// or `branch <name>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiver: Option<String>,
    /// Labels that switch nothing, and bots switched off that it would wait
    /// for otherwise, review checks that are done without a result, and
    /// required checks whose workflow run waits for approval.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Whether a required bot is done with the head.
#[derive(Debug, Serialize)]
pub struct BotReady {
    pub bot: String,
    pub ready: bool,
    /// Whether the pull request does not wait for the bot, by `--waive`, by
    /// the label that switches it off, by its author or branch, or as it
    /// comes from a fork.
    pub waived: bool,
    pub state: Progress,
    /// How many reviews of the head came to `clean` or `findings`.
    pub passes: u32,
    /// How many are needed.
    pub needed: u32,
    pub url: Option<String>,
    /// The earlier commit whose result counts for the head, as both change
    /// the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// How many reviews of the pull request came to `clean` or `findings`,
    /// one per commit, if the bot has a limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviews: Option<u32>,
    /// How many reviews of the pull request the bot gets at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_reviews: Option<u32>,
}

impl BotReady {
    /// Whether the bot had as many reviews of the pull request as it gets.
    pub fn at_limit(&self) -> bool {
        self.reviews
            .zip(self.max_reviews)
            .is_some_and(|(reviews, max)| reviews >= max)
    }
}

/// A count for each bot, by name; the last one of a bot counts.
pub type PerBot = [(String, u32)];

/// What `ready` waits for, beyond the configuration.
#[derive(Debug, Default, Clone, Copy)]
pub struct Options<'a> {
    /// The required bots. Default: the configured ones.
    pub bots: &'a [String],
    /// How many reviews of the head each named bot needs.
    pub clean_streak: &'a [(String, u32)],
    /// How many reviews of the pull request each named bot gets at most.
    pub max_reviews: &'a [(String, u32)],
    /// The bots the pull request does not wait for.
    pub waive: &'a [String],
    /// The bots chosen for the pull request, if already read; see
    /// [`select`].
    pub selection: Option<&'a Selection>,
    /// Whether to leave the checks out, for a gate that is a check itself.
    pub ignore_checks: bool,
}

impl Options<'_> {
    /// The bots named in the options.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.bots
            .iter()
            .chain(self.clean_streak.iter().map(|(bot, _)| bot))
            .chain(self.max_reviews.iter().map(|(bot, _)| bot))
            .chain(self.waive)
    }
}

/// What the base branch wants before a merge; nothing once `pull` is closed.
async fn base_rules<F: Forge>(ctx: &Ctx<'_, F>, pull: &Pull) -> Result<BaseRules> {
    if pull.open {
        ctx.forge.base_rules(ctx.pr, &pull.base).await
    } else {
        Ok(BaseRules::default())
    }
}

/// The word for a pull request behind its base: `BEHIND`, or `BEHIND
/// updating` where the repository brings it up to date by itself.
#[must_use]
pub fn behind_word(updating: bool) -> &'static str {
    if updating {
        "BEHIND updating"
    } else {
        "BEHIND"
    }
}

/// Whether `pull` is behind a base that wants it up to date, and whether
/// the repository then brings it up to date by itself, which it can't for
/// a pull request from a fork.
async fn behind<F: Forge>(ctx: &Ctx<'_, F>, pull: &Pull, up_to_date: bool) -> Result<(bool, bool)> {
    let behind = up_to_date && ctx.forge.behind(ctx.pr, &pull.base, &pull.head).await?;
    Ok((
        behind,
        behind && !pull.fork && updates_branches(ctx, pull).await?,
    ))
}

/// The `required` checks of the head of `pull` whose newest workflow run
/// waits for approval.
async fn awaiting<F: Forge>(
    ctx: &Ctx<'_, F>,
    pull: &Pull,
    required: &[String],
) -> Result<Vec<Check>> {
    if required.is_empty() {
        return Ok(Vec::new());
    }
    let mut checks = ctx.forge.awaiting_approval(ctx.pr, &pull.head).await?;
    // GitHub merges while a run that no required check comes from waits.
    checks.retain(|check| required.contains(&check.name));
    Ok(checks)
}

/// The checks that passed, those that did not, see [`split`], and a warning
/// for each of the `required` ones that waits for approval. `None`: no check
/// counts.
async fn sorted<F: Forge>(
    ctx: &Ctx<'_, F>,
    pull: &Pull,
    checks: Vec<Check>,
    required: Option<Vec<String>>,
) -> Result<(Vec<Check>, Vec<Check>, Vec<String>)> {
    let Some(required) = required else {
        return Ok(Default::default());
    };
    let awaiting = awaiting(ctx, pull, &required).await?;
    let warnings = awaiting
        .iter()
        .map(|check| {
            format!(
                "check \"{}\" waits for approval of its workflow run: {}",
                check.name,
                check.url.as_deref().unwrap_or("-")
            )
        })
        .collect();
    let (passed, failed) = split(checks, required, awaiting);
    Ok((passed, failed, warnings))
}

/// The checks that passed, and those that did not. Of the `required` ones,
/// those not in `checks` are pending: GitHub lists a check only once
/// something reports it, and does not merge before. So are those `awaiting`
/// approval, whatever an earlier run of them came to.
fn split(
    mut checks: Vec<Check>,
    required: Vec<String>,
    awaiting: Vec<Check>,
) -> (Vec<Check>, Vec<Check>) {
    checks.retain(|c| {
        c.state != CheckState::Success || awaiting.iter().all(|waits| waits.name != c.name)
    });
    checks.extend(awaiting);
    let missing: Vec<Check> = required
        .into_iter()
        .filter(|name| checks.iter().all(|c| c.name != *name))
        .map(|name| Check {
            name,
            state: CheckState::Pending,
            url: None,
            report: None,
            running: None,
            skipped: false,
            annotations: 0,
        })
        .collect();
    checks
        .into_iter()
        .chain(missing)
        .partition(|c| c.state == CheckState::Success)
}

/// Fails unless every bot in `names` is configured and enabled.
pub fn known<'a>(
    specs: &BTreeMap<String, BotSpec>,
    names: impl IntoIterator<Item = &'a String>,
) -> Result<()> {
    for name in names {
        if !specs.get(name).is_some_and(|s| s.enabled) {
            bail!("unknown bot {name}");
        }
    }
    Ok(())
}

/// How many reviews of the pull request the bot `name` gets at most: the
/// last of `overrides` that names it, else its configuration.
pub(super) fn max_reviews(spec: &BotSpec, overrides: &[(String, u32)], name: &str) -> Option<u32> {
    overrides
        .iter()
        .rfind(|(bot, _)| bot == name)
        .map(|(_, n)| *n)
        .or(spec.ready.max_reviews)
}

/// How many reviews of the pull request came to `clean` or `findings` for
/// each bot, one per commit, by name, the heads a force push replaced
/// included. Only a token that may read the checks of the head reads those
/// of the other commits. The heads a force push replaced are read only until
/// every bot of `limits` has as many reviews as its limit.
pub(super) async fn reviews<F: Forge>(
    ctx: &Ctx<'_, F>,
    snapshot: &Snapshot,
    limits: &BTreeMap<&str, u32>,
) -> Result<BTreeMap<String, u32>> {
    let count = |earlier: &[Check]| -> BTreeMap<String, u32> {
        rounds(&ctx.config.bots, snapshot, earlier)
            .into_iter()
            .map(|(bot, rounds)| (bot, rounds.passed()))
            .collect()
    };
    let enough = |earlier: &[Check]| {
        let reviews = count(earlier);
        limits
            .iter()
            .all(|(bot, max)| reviews.get(*bot).copied().unwrap_or(0) >= *max)
    };
    let earlier = earlier_checks(ctx, snapshot, enough).await?;
    Ok(count(&earlier))
}

/// The checks of the other commits of the pull request and of the heads
/// force pushes replaced. Only a token that may read the checks of the head
/// reads them; the warning of the status says so. Reading the replaced heads
/// stops once the checks read are `enough`.
pub(super) async fn earlier_checks<F: Forge>(
    ctx: &Ctx<'_, F>,
    snapshot: &Snapshot,
    enough: impl Fn(&[Check]) -> bool,
) -> Result<Vec<Check>> {
    let mut earlier = Vec::new();
    if snapshot.checks.is_ok() {
        earlier = ctx.forge.commit_checks(ctx.pr).await?;
        super::status::claim(ctx, &mut earlier).await?;
        // A head that a force push replaced is no longer a commit of the
        // pull request, but its reviews count all the same.
        let heads: BTreeSet<String> = ctx.forge.earlier_heads(ctx.pr).await?.into_iter().collect();
        for head in heads {
            if enough(&earlier) {
                break;
            }
            // A head that GitHub no longer has counts no review: at worst the
            // bot gets one more.
            if let Ok(mut checks) = ctx.forge.checks(ctx.pr, &head).await {
                super::status::claim(ctx, &mut checks).await?;
                earlier.extend(checks);
            }
        }
    }
    Ok(earlier)
}

/// The bots `ready` waits for: those of `selection`, else those that took
/// part, whose results rlp can read, or are configured as required.
fn required<F>(ctx: &Ctx<'_, F>, selection: &Selection, status: &Status) -> Vec<String> {
    let specs = &ctx.config.bots;
    let took_part = |name: &str| status.bots.iter().find(|b| b.bot == name);
    let mut required = selection.chosen(|| {
        specs
            .iter()
            .filter(|(name, spec)| {
                spec.enabled
                    && spec.ready.required.unwrap_or_else(|| {
                        // rlp can only wait for results it can read.
                        spec.request != Request::Off
                            && !spec.outcome.is_empty()
                            && took_part(name).is_some()
                    })
            })
            .map(|(name, _)| name.clone())
            .collect()
    });
    // A bot that declined the head drops out if its configuration says so.
    required.retain(|name| {
        specs[name].ready.on_declined == OnDeclined::Block
            || took_part(name).is_none_or(|b| b.state != Progress::Done(State::Declined))
    });
    required
}

/// The bots of `options`, or those the pull request selects.
async fn selection<F: Forge>(
    ctx: &Ctx<'_, F>,
    options: &Options<'_>,
    snapshot: &Snapshot,
) -> Result<Selection> {
    match options.selection {
        Some(selection) => Ok(selection.clone()),
        None => select(ctx, options.bots, &snapshot.pull).await,
    }
}

/// Whether the pull request is ready to merge. It never is while no bot is
/// required, unless its author or branch waives every bot.
pub async fn ready<F: Forge>(ctx: &Ctx<'_, F>, options: &Options<'_>) -> Result<Readiness> {
    let specs = &ctx.config.bots;
    known(specs, options.names())?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(specs, &snapshot);
    let took_part = |name: &str| status.bots.iter().find(|b| b.bot == name);

    let selection = selection(ctx, options, &snapshot).await?;
    let names = required(ctx, &selection, &status);
    let required: Vec<&str> = names.iter().map(String::as_str).collect();
    let all_waived = selection.waiver.clone();
    let waived = |name: &str| {
        all_waived.is_some()
            || options.waive.iter().any(|w| w == name)
            || snapshot.pull.fork && specs[name].ready.waive_forks
            || selection.is_off(name)
    };
    let streaks: BTreeMap<&str, u32> = options
        .clean_streak
        .iter()
        .map(|(bot, n)| (bot.as_str(), *n))
        .collect();
    let limits: BTreeMap<&str, u32> = required
        .iter()
        .filter_map(|name| {
            Some((
                *name,
                max_reviews(&specs[*name], options.max_reviews, name)?,
            ))
        })
        .collect();
    let reviews = if limits.is_empty() {
        BTreeMap::new()
    } else {
        reviews(ctx, &snapshot, &limits).await?
    };

    let bots: Vec<BotReady> = required
        .into_iter()
        .map(|name| {
            // A bot is never done without a result.
            let needed = streaks
                .get(name)
                .copied()
                .unwrap_or(specs[name].ready.clean_streak)
                .max(1);
            let (state, passes, url, commit) = took_part(name)
                .map_or((Progress::Waiting, 0, None, None), |b| {
                    (b.state, b.passes, b.url.clone(), b.commit.clone())
                });
            let open = status
                .open_threads
                .iter()
                .any(|t| t.bot.as_deref() == Some(name));
            let waived = waived(name);
            let max_reviews = limits.get(name).copied();
            let mut bot = BotReady {
                bot: name.to_owned(),
                // A later error or quota for the head ends the streak.
                ready: waived
                    || passes >= needed
                        && matches!(state, Progress::Done(State::Clean | State::Findings))
                        && !open,
                waived,
                state,
                passes,
                needed,
                url,
                commit,
                reviews: max_reviews.map(|_| reviews.get(name).copied().unwrap_or(0)),
                max_reviews,
            };
            // A bot at its limit is no longer asked; its last review still
            // counts while it runs, and its threads while they are open.
            bot.ready |= bot.at_limit() && state != Progress::Reviewing && !open;
            bot
        })
        .collect();
    let missing = missing::results(specs, &snapshot, &status, &bots);
    // Without the checks, nothing is ready: some bots report only in them.
    let checks = snapshot.checks?;
    let pull = &snapshot.pull;
    let rules = base_rules(ctx, pull).await?;
    let required = (!options.ignore_checks).then_some(rules.checks);
    let (passed, checks, awaiting) = sorted(ctx, pull, checks, required).await?;
    let warnings = [selection.warnings, missing, awaiting].concat();
    // Without a bot, nothing has reviewed the pull request yet, unless it needs no review.
    let reviewed = (!bots.is_empty() || all_waived.is_some()) && bots.iter().all(|b| b.ready);
    let (behind, updating) = behind(ctx, pull, rules.up_to_date).await?;
    let clear = status.open_threads.is_empty() && checks.is_empty() && !pull.conflict && !behind;
    Ok(Readiness {
        ready: reviewed && clear && pull.open,
        title: one_line(&pull.title),
        conflict: pull.conflict,
        behind,
        updating,
        closed: !snapshot.pull.open,
        merged: snapshot.pull.merged.is_some(),
        waiver: all_waived,
        head: status.head,
        bots,
        open_threads: status.open_threads,
        checks,
        passed,
        warnings,
    })
}
