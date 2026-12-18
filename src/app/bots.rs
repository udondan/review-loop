//! Which bots are active, and switching them on and off: for a checkout or
//! you, see [`crate::config::active`]; for a pull request with its labels,
//! see [`super::selection`].

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use super::Ctx;
use super::rounds::{self, Rounds};
use super::status::{Progress, Snapshot, summarize};
use crate::bots::Request;
use crate::config::Config;
use crate::config::active::{self, Source};
use crate::forge::Forge;
use crate::pr_ref::PrRef;

mod pull;

pub use pull::{for_pull, switch};

/// The bots and whether each is active.
#[derive(Debug, Serialize)]
pub struct BotList {
    /// Where the active bots come from.
    pub source: Source,
    /// The file they come from, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// Every enabled bot, by name.
    pub bots: Vec<BotEntry>,
    /// Why the reviews may be incomplete, if they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Labels that switch nothing, and bots switched off that the pull
    /// request would wait for otherwise.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A bot and whether it is active.
#[derive(Debug, Serialize)]
pub struct BotEntry {
    pub bot: String,
    pub active: Activity,
    /// Whether a label of the pull request switches it, or is about to.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub label: bool,
    /// Whether `rlp` can ask it for a review.
    pub can_request: bool,
    /// How it reviewed the pull request, if one is given and the bot is
    /// active or took part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}
/// How a bot reviewed a pull request.
#[derive(Debug, Serialize)]
pub struct Review {
    /// How far its review of the head is.
    pub state: Progress,
    /// What its reviews came to, one per commit.
    pub rounds: Rounds,
    pub findings: Findings,
    /// How many reviews of the pull request it gets at most, as configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_reviews: Option<u32>,
}

/// The findings of a bot on a pull request.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Findings {
    /// The recorded and the open findings.
    pub total: usize,
    /// The findings that are neither fixed nor rejected.
    pub open: usize,
}

/// Adds to `list` how each bot that is active or took part reviewed the
/// pull request of `ctx`.
pub async fn review<F: Forge>(ctx: &Ctx<'_, F>, list: &mut BotList) -> Result<()> {
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(&ctx.config.bots, &snapshot);
    // The same reviews `ready` counts toward `max_reviews`.
    let earlier = super::ready::earlier_checks(ctx, &snapshot, |_| false).await?;
    let mut rounds = rounds::rounds(&ctx.config.bots, &snapshot, &earlier);
    let report = super::report::report(ctx).await?;
    for entry in &mut list.bots {
        let name = entry.bot.as_str();
        let state = match status.bots.iter().find(|b| b.bot == name) {
            Some(bot) => bot.state,
            None if entry.active == Activity::On || rounds.contains_key(name) => Progress::Waiting,
            None => continue,
        };
        let mut rounds = rounds.remove(name).unwrap_or_default();
        let owed = matches!(state, Progress::Waiting | Progress::Reviewing);
        rounds.pending = u32::from(owed && entry.active != Activity::Off);
        let open = report
            .open
            .iter()
            .filter(|f| f.bot.as_deref() == Some(name))
            .count();
        let recorded = report
            .entries
            .iter()
            .filter(|e| e.bot.as_deref() == Some(name))
            .count();
        entry.review = Some(Review {
            state,
            rounds,
            findings: Findings {
                total: recorded + open,
                open,
            },
            max_reviews: ctx.config.bots[name].ready.max_reviews,
        });
    }
    list.warning = status.warning;
    Ok(())
}

/// Whether a bot is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    On,
    Off,
    /// No bot is chosen: it counts if it takes part.
    Auto,
}

impl Activity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "ON",
            Self::Off => "OFF",
            Self::Auto => "AUTO",
        }
    }
}

/// The file a change is written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The file in the git directory of the checkout.
    Local,
    /// The user configuration.
    Global,
}

/// A change of the active bots.
#[derive(Debug, Clone, Copy)]
pub enum Change<'a> {
    On(&'a [String]),
    Off(&'a [String]),
    /// Removes the active bots from the file, so the next one counts.
    Reset,
}

/// The bots, and whether each is active for `pr`, or for the checkout.
pub fn list(config: &Config, pr: Option<&PrRef>) -> Result<BotList> {
    let active = config.active_bots(pr)?;
    // Fails like `ready` on a name that is unknown or disabled; `rlp bots off`
    // removes it, since a change comes before the list.
    super::ready::known(&config.bots, &active.bots)
        .with_context(|| format!("ready.bots of the {} configuration", active.source.as_str()))?;
    let file = match active.source {
        Source::Local => config.active_files.local(),
        Source::User => config.active_files.user.clone(),
        Source::Repo | Source::Default => None,
    };
    let bots = config
        .bots
        .iter()
        .filter(|(_, spec)| spec.enabled)
        .map(|(name, spec)| {
            let activity = if active.bots.is_empty() {
                if spec.ready.required == Some(true) {
                    Activity::On
                } else {
                    Activity::Auto
                }
            } else if active.bots.contains(name) {
                Activity::On
            } else {
                Activity::Off
            };
            BotEntry {
                bot: name.clone(),
                active: activity,
                label: false,
                // A bot that reviews every push by itself is never asked.
                can_request: !matches!(spec.request, Request::Auto | Request::Off),
                review: None,
            }
        })
        .collect();
    Ok(BotList {
        source: active.source,
        file,
        bots,
        warning: None,
        warnings: Vec::new(),
    })
}

/// The file a change goes to by default: the file in the git directory if
/// there is one, else the user configuration.
pub fn default_scope(config: &Config) -> Scope {
    match config.active_files.local() {
        Some(path) if path.exists() => Scope::Local,
        _ => Scope::Global,
    }
}

/// Applies `changes`, in order, to the file of `scope`: by default the file
/// in the git directory if there is one, else the user configuration. A
/// change without a list starts from the bots active now, or else from those
/// configured as required. Writes the file once, and only if every change
/// succeeds. A local list that only repeats the bots active without it is
/// removed, as by a reset. Returns the file it wrote.
pub fn change(config: &Config, changes: &[Change<'_>], scope: Option<Scope>) -> Result<PathBuf> {
    let files = &config.active_files;
    let scope = scope.unwrap_or_else(|| default_scope(config));
    let path = match scope {
        Scope::Local => files
            .local()
            .context("not in a git checkout, so there is no local file")?,
        Scope::Global => files
            .user
            .clone()
            .context("there is no user configuration file")?,
    };
    // A reset first needs no list, so it also clears a broken one.
    let mut bots = match (changes.first(), scope) {
        (Some(Change::Reset), _) => None,
        (_, Scope::Local) => active::read_local(&path)?,
        (_, Scope::Global) => active::read_bots(&path)?,
    };
    for change in changes {
        let (names, on) = match *change {
            Change::On(names) => (names, true),
            Change::Off(names) => (names, false),
            Change::Reset => {
                bots = None;
                continue;
            }
        };
        let mut list = match bots.take() {
            Some(list) => list,
            None => start(config, scope)?,
        };
        // A saved name stays removable after its bot was disabled.
        super::ready::known(
            &config.bots,
            names.iter().filter(|name| on || !list.contains(name)),
        )?;
        if on {
            list.extend(names.iter().cloned());
        } else {
            list.retain(|bot| !names.contains(bot));
        }
        list.sort_unstable();
        list.dedup();
        if list.is_empty() {
            bail!("no bot would be active; `rlp bots reset` goes back to the bots that take part");
        }
        bots = Some(list);
    }
    if scope == Scope::Local && bots.is_some() && bots == Some(beneath(config)?) {
        bots = None;
    }
    active::write(&path, bots.as_deref(), scope == Scope::Local)?;
    Ok(path)
}

/// The bots active without the local file, in order; none when no list
/// chooses them.
fn beneath(config: &Config) -> Result<Vec<String>> {
    let without = active::Files {
        git_dir: None,
        ..config.active_files.clone()
    };
    let mut bots = without.active(&config.ready.bots, None)?.bots;
    bots.sort_unstable();
    bots.dedup();
    Ok(bots)
}

/// The bots a file without a list starts from: for the local file those
/// active without it, else the bots configured as required.
fn start(config: &Config, scope: Scope) -> Result<Vec<String>> {
    if scope == Scope::Local {
        let bots = beneath(config)?;
        if !bots.is_empty() {
            return Ok(bots);
        }
    }
    Ok(config
        .bots
        .iter()
        .filter(|(_, spec)| spec.enabled && spec.ready.required == Some(true))
        .map(|(name, _)| name.clone())
        .collect())
}
