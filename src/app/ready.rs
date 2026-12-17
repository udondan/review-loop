//! Whether a pull request is ready to merge: every required bot is done with
//! its head, no review thread is open, every check passed and it is open.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use super::Ctx;
use super::rounds::rounds;
use super::status::{OpenThread, Progress, Snapshot, Status, summarize};
use crate::bots::{BotSpec, OnDeclined, Request, State};
use crate::forge::{Check, CheckState, Forge};

/// Whether a pull request is ready to merge, and what it waits for.
#[derive(Debug, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the JSON output, not states of one machine"
)]
pub struct Readiness {
    pub ready: bool,
    pub head: String,
    /// The required bots, by name.
    pub bots: Vec<BotReady>,
    pub open_threads: Vec<OpenThread>,
    /// The checks that did not pass.
    pub checks: Vec<Check>,
    /// The checks that passed, or were skipped.
    pub passed: Vec<Check>,
    /// Whether it conflicts with its base branch.
    pub conflict: bool,
    /// Whether it lacks commits of its base branch that the base requires
    /// before a merge.
    pub behind: bool,
    /// Whether it is closed or merged.
    pub closed: bool,
    /// Why it waits for no bot, by its author or branch: `author <login>`
    /// or `branch <name>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiver: Option<String>,
}

/// Whether a required bot is done with the head.
#[derive(Debug, Serialize)]
pub struct BotReady {
    pub bot: String,
    pub ready: bool,
    /// Whether the pull request does not wait for the bot, by `--waive`, by
    /// its label, by its author or branch, or as it comes from a fork.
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
    /// The only labels that may waive a bot. Default: every label.
    pub trusted_labels: Option<&'a [String]>,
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

/// The bots chosen for the pull request: `explicit`, or else the active bots
/// of the configuration. `None`: none is chosen, so the bots that took part
/// count, and those configured as required.
pub(super) fn chosen<F>(ctx: &Ctx<'_, F>, explicit: &[String]) -> Result<Option<Vec<String>>> {
    if !explicit.is_empty() {
        return Ok(Some(explicit.to_vec()));
    }
    let active = ctx.config.active_bots(Some(ctx.pr))?;
    known(&ctx.config.bots, &active.bots)
        .with_context(|| format!("ready.bots of the {} configuration", active.source.as_str()))?;
    Ok((!active.bots.is_empty()).then_some(active.bots))
}

/// The bots `ready` waits for: `explicit`, else the chosen ones, else those
/// that took part, whose results rlp can read, or are configured as required.
fn required<F>(ctx: &Ctx<'_, F>, explicit: &[String], status: &Status) -> Result<Vec<String>> {
    let specs = &ctx.config.bots;
    let took_part = |name: &str| status.bots.iter().find(|b| b.bot == name);
    let chosen = chosen(ctx, explicit)?;
    let mut required: Vec<String> = if let Some(chosen) = chosen {
        chosen
    } else {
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
    };
    // A bot that declined the head drops out if its configuration says so.
    required.retain(|name| {
        specs[name].ready.on_declined == OnDeclined::Block
            || took_part(name).is_none_or(|b| b.state != Progress::Done(State::Declined))
    });
    required.sort_unstable();
    required.dedup();
    Ok(required)
}

/// Whether the pull request is ready to merge. It never is while no bot is
/// required, unless its author or branch waives every bot.
pub async fn ready<F: Forge>(ctx: &Ctx<'_, F>, options: &Options<'_>) -> Result<Readiness> {
    let specs = &ctx.config.bots;
    known(specs, options.names())?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(specs, &snapshot);
    let took_part = |name: &str| status.bots.iter().find(|b| b.bot == name);

    let names = required(ctx, options.bots, &status)?;
    let required: Vec<&str> = names.iter().map(String::as_str).collect();
    let all_waived = ctx.config.ready.waiver(&snapshot.pull);
    let waived = |name: &str| {
        all_waived.is_some()
            || options.waive.iter().any(|w| w == name)
            || snapshot.pull.fork && specs[name].ready.waive_forks
            || ctx.config.ready.waived_by_label(
                options.trusted_labels.unwrap_or(&snapshot.pull.labels),
                name,
            )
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
    // Without the checks, nothing is ready: some bots report only in them.
    let checks = snapshot.checks?;
    let (passed, checks): (Vec<Check>, Vec<Check>) = if options.ignore_checks {
        (Vec::new(), Vec::new())
    } else {
        checks
            .into_iter()
            .partition(|c| c.state == CheckState::Success)
    };
    // Without a bot, nothing has reviewed the pull request yet, unless it needs no review.
    let reviewed = (!bots.is_empty() || all_waived.is_some()) && bots.iter().all(|b| b.ready);
    let pull = &snapshot.pull;
    let behind = pull.open && ctx.forge.behind(ctx.pr, &pull.base, &pull.head).await?;
    let clear = status.open_threads.is_empty() && checks.is_empty() && !pull.conflict && !behind;
    Ok(Readiness {
        ready: reviewed && clear && pull.open,
        conflict: pull.conflict,
        behind,
        closed: !snapshot.pull.open,
        waiver: all_waived,
        head: status.head,
        bots,
        open_threads: status.open_threads,
        checks,
        passed,
    })
}
