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
                // A bot that reviews every push by itself is never asked.
                can_request: !matches!(spec.request, Request::Auto | Request::Off),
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

/// Applies `changes`, in order, to the file of `scope`: by default the file
/// in the git directory if there is one, else the user configuration. A
/// change without a list starts from the bots active now, or else from those
/// configured as required. Writes the file once, and only if every change
/// succeeds. Returns the file it wrote.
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
    active::write(&path, bots.as_deref(), scope == Scope::Local)?;
    Ok(path)
}

/// The bots a file without a list starts from: for the local file those
/// active without it, else the bots configured as required.
fn start(config: &Config, scope: Scope) -> Result<Vec<String>> {
    if scope == Scope::Local {
        let without = active::Files {
            git_dir: None,
            ..config.active_files.clone()
        };
        let bots = without.active(&config.ready.bots, None)?.bots;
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
