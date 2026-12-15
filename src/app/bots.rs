//! Which bots are active, and switching them on and off; see
//! [`crate::config::active`].

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::bots::Request;
use crate::config::Config;
use crate::config::active::{self, Source};
use crate::pr_ref::PrRef;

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
}

/// A bot and whether it is active.
#[derive(Debug, Serialize)]
pub struct BotEntry {
    pub bot: String,
    pub active: Activity,
    /// Whether `rlp` can ask it for a review.
    pub can_request: bool,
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
                can_request: spec.request != Request::Off,
            }
        })
        .collect();
    Ok(BotList {
        source: active.source,
        file,
        bots,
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

/// Applies `change` to the file of `scope`: by default the file in the git
/// directory if there is one, else the user configuration. The first change
/// starts from the bots active now, or else from those configured as
/// required. Returns the file it wrote.
pub fn change(config: &Config, change: Change<'_>, scope: Option<Scope>) -> Result<PathBuf> {
    let files = &config.active_files;
    let local = files.local();
    let scope = scope.unwrap_or_else(|| default_scope(config));
    let path = match scope {
        Scope::Local => local.context("not in a git checkout, so there is no local file")?,
        Scope::Global => files
            .user
            .clone()
            .context("there is no user configuration file")?,
    };
    let (names, on) = match change {
        Change::On(names) => (names, true),
        Change::Off(names) => (names, false),
        Change::Reset => {
            active::write(&path, None, scope == Scope::Local)?;
            return Ok(path);
        }
    };
    super::ready::known(&config.bots, names)?;
    // The local file starts from what is active without it.
    let current = match scope {
        Scope::Local => active::read_local(&path)?
            .or(Some(config.active_bots(None)?.bots).filter(|b| !b.is_empty())),
        Scope::Global => active::read_bots(&path)?,
    };
    let mut bots = current.unwrap_or_else(|| {
        config
            .bots
            .iter()
            .filter(|(_, spec)| spec.enabled && spec.ready.required == Some(true))
            .map(|(name, _)| name.clone())
            .collect()
    });
    if on {
        bots.extend(names.iter().cloned());
    } else {
        bots.retain(|bot| !names.contains(bot));
    }
    bots.sort_unstable();
    bots.dedup();
    if bots.is_empty() {
        bail!("no bot would be active; `rlp bots reset` goes back to the bots that take part");
    }
    active::write(&path, Some(&bots), scope == Scope::Local)?;
    Ok(path)
}
