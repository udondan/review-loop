//! Whether a pull request is ready to merge: every required bot is done with
//! its head, no review thread is open, every check passed and it is open.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::Ctx;
use super::status::{OpenThread, Progress, Snapshot, summarize};
use crate::bots::{BotSpec, OnDeclined, Request, State};
use crate::config::Config;
use crate::forge::{Check, CheckState, Forge};
use crate::pr_ref::PrRef;
use crate::store::Store;

/// Whether a pull request is ready to merge, and what it waits for.
#[derive(Debug, Serialize, Deserialize)]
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
#[derive(Debug, Serialize, Deserialize)]
pub struct BotReady {
    pub bot: String,
    pub ready: bool,
    /// Whether the pull request does not wait for the bot, by `--waive`, by
    /// its label, or by its author or branch.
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
}

/// The name under which the store keeps the latest readiness of a pull
/// request.
pub const SAVED: &str = "ready";

/// What a kept readiness was asked for: a later call with other options,
/// or after the active bots changed, must not take it for its own.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Asked {
    bots: Vec<String>,
    clean_streak: Vec<(String, u32)>,
    waive: Vec<String>,
    ignore_checks: bool,
}

impl Asked {
    /// What `options` ask for `pr`, with the active bots of `config` when
    /// they name none. `None`: the active bots can't be read.
    fn new(config: &Config, pr: &PrRef, options: &Options<'_>) -> Option<Self> {
        let bots = if options.bots.is_empty() {
            config.active_bots(Some(pr)).ok()?.bots
        } else {
            options.bots.to_vec()
        };
        Some(Self {
            bots,
            clean_streak: options.clean_streak.to_vec(),
            waive: options.waive.to_vec(),
            ignore_checks: options.ignore_checks,
        })
    }
}

/// A readiness as [`keep`] keeps it.
#[derive(Debug, Serialize, Deserialize)]
struct Kept<R> {
    asked: Asked,
    readiness: R,
}

/// Keeps `readiness`, found with `options`, for [`saved`], if `keep`; says
/// why it could not.
pub fn keep<F>(
    ctx: &Ctx<'_, F>,
    options: &Options<'_>,
    readiness: &Readiness,
    keep: bool,
) -> Option<String> {
    // Active bots that can't be read fail `ready` before it gets here.
    let asked = Asked::new(ctx.config, ctx.pr, options).filter(|_| keep);
    let kept = asked.map_or(Ok(()), |asked| {
        ctx.store.save(ctx.pr, SAVED, &Kept { asked, readiness })
    });
    kept.err().map(|err| format!("{err:#}"))
}

/// Removes the readiness [`keep`] kept, if `forget`; says why it could not.
pub fn forget<F>(ctx: &Ctx<'_, F>, forget: bool) -> Option<String> {
    let forgotten = if forget {
        ctx.store.forget(ctx.pr, SAVED)
    } else {
        Ok(())
    };
    forgotten.err().map(|err| format!("{err:#}"))
}

/// The readiness of `pr` kept at most `max_age` seconds ago with the same
/// `options` and active bots of `config`, if any.
pub fn saved(
    store: &Store,
    config: &Config,
    pr: &PrRef,
    options: &Options<'_>,
    max_age: Option<u64>,
) -> Option<Readiness> {
    let kept: Kept<Readiness> = store.saved(pr, SAVED, Duration::from_secs(max_age?))?;
    (Some(kept.asked) == Asked::new(config, pr, options)).then_some(kept.readiness)
}

/// What `ready` waits for, beyond the configuration.
#[derive(Debug, Default, Clone, Copy)]
pub struct Options<'a> {
    /// The required bots. Default: the configured ones.
    pub bots: &'a [String],
    /// How many reviews of the head each named bot needs.
    pub clean_streak: &'a [(String, u32)],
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

/// Whether the pull request is ready to merge. It never is while no bot is
/// required, unless its author or branch waives every bot.
pub async fn ready<F: Forge>(ctx: &Ctx<'_, F>, options: &Options<'_>) -> Result<Readiness> {
    let specs = &ctx.config.bots;
    known(specs, options.names())?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(specs, &snapshot);
    let took_part = |name: &str| status.bots.iter().find(|b| b.bot == name);

    let chosen = chosen(ctx, options.bots)?;
    let mut required: Vec<&str> = if let Some(chosen) = &chosen {
        chosen.iter().map(String::as_str).collect()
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
            .map(|(name, _)| name.as_str())
            .collect()
    };
    // A bot that declined the head drops out if its configuration says so.
    required.retain(|name| {
        specs[*name].ready.on_declined == OnDeclined::Block
            || took_part(name).is_none_or(|b| b.state != Progress::Done(State::Declined))
    });
    required.sort_unstable();
    required.dedup();
    let all_waived = ctx.config.ready.waiver(&snapshot.pull);
    let waived = |name: &str| {
        all_waived.is_some()
            || options.waive.iter().any(|w| w == name)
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
            BotReady {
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
            }
        })
        .collect();
    // Without the checks, nothing is ready: some bots report only in them.
    let checks = snapshot.checks?;
    let checks: Vec<Check> = if options.ignore_checks {
        Vec::new()
    } else {
        checks
            .into_iter()
            .filter(|c| c.state != CheckState::Success)
            .collect()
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
    })
}
