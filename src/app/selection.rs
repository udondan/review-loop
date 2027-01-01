//! Which bots a pull request waits for and asks for a review.
//!
//! The base set comes from the first of these that names bots: `--bot`,
//! `ready.bots` of the repository configuration of the base branch, the
//! active bots of [`crate::config::active`]. Without one, the bots that took
//! part count. On top of it, the labels `ready.on_label` and
//! `ready.off_label` switch a bot on or off for the pull request; only a
//! label that someone with write access added last counts, and off wins.
//!
//! Where the repository names the bots, a personal list that differs from
//! it reaches the pull request as labels, so `rlp gate` waits for the same
//! bots: a bot only in the personal list gets the on label, one only in the
//! repository's the off label. A bot that already has one of the labels
//! keeps it.
//!
//! `ready.waive_authors` and `ready.waive_branches` count from the loaded
//! configuration and, unless `--bot` names the bots, from the repository
//! configuration of the base branch, like in `rlp gate`.

use std::collections::BTreeSet;

use anyhow::{Context, Result};
use toml::{Table, Value};

use super::Ctx;
use super::ready::known;
use crate::config::active::{Active, Source};
use crate::config::{REPO_FILE, ReadyConfig};
use crate::forge::{Forge, Pull};

/// The bots chosen for a pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// The bots chosen before the labels. `None`: the bots that took part,
    /// and those configured as required.
    pub base: Option<Vec<String>>,
    /// `ready.bots` of the repository configuration, if it names bots.
    pub repo: Option<Vec<String>>,
    /// The bots switched on, by a label or one about to be added.
    pub on: BTreeSet<String>,
    /// The bots switched off, by a label or one about to be added.
    pub off: BTreeSet<String>,
    /// The labels to add, so the pull request shows the personal list.
    pub add: Vec<String>,
    /// What does not count, or switches off a bot of the base set.
    pub warnings: Vec<String>,
    /// Why the pull request waits for no bot, see [`ReadyConfig::waiver`].
    pub waiver: Option<String>,
}

/// What the repository configuration of the base branch sets in `ready`.
#[derive(Default)]
struct RepoReady {
    /// The bots enabled here; `None` if it names none.
    bots: Option<Vec<String>>,
    /// Why the pull request waits for no bot.
    waiver: Option<String>,
    /// Whether the repository brings the pull request up to date by itself.
    updates_branches: bool,
}

impl Selection {
    /// Exactly the bots `names`, without labels.
    pub fn only(names: &[String]) -> Self {
        Self {
            base: Some(names.to_vec()),
            ..Self::default()
        }
    }

    /// Whether the bot `name` is switched off for the pull request.
    pub fn is_off(&self, name: &str) -> bool {
        self.off.contains(name)
    }

    /// The bots to wait for and ask: the base set, or else `fallback`, and
    /// those switched on, sorted and each once.
    pub fn chosen(&self, fallback: impl FnOnce() -> Vec<String>) -> Vec<String> {
        let mut names = self.base.clone().unwrap_or_else(fallback);
        names.extend(self.on.iter().cloned());
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Adds the labels of `add` to the pull request of `ctx`, unless
    /// `dry_run`: the labels added, and the warnings with one for each label
    /// that failed. Without write access, the gate decides without them.
    pub async fn apply<F: Forge>(
        &self,
        ctx: &Ctx<'_, F>,
        dry_run: bool,
    ) -> (Vec<String>, Vec<String>) {
        let mut added = Vec::new();
        let mut warnings = self.warnings.clone();
        for label in self.add.iter().filter(|_| !dry_run) {
            match ctx.forge.add_label(ctx.pr, label).await {
                Ok(()) => added.push(label.clone()),
                Err(err) => warnings.push(format!("can't add {label}: {err:#}")),
            }
        }
        (added, warnings)
    }
}

/// The bots chosen for the pull request `pull`: `explicit` is the base set
/// if not empty.
pub async fn select<F: Forge>(
    ctx: &Ctx<'_, F>,
    explicit: &[String],
    pull: &Pull,
) -> Result<Selection> {
    let mut warnings = Vec::new();
    // `--bot` overrides every list, so none of them is read.
    let (repo, personal) = if explicit.is_empty() {
        lists(ctx, pull, &mut warnings).await?
    } else {
        (RepoReady::default(), None)
    };
    let waiver = ctx.config.ready.waiver(pull).or(repo.waiver);
    let repo = repo.bots;
    let personal = personal.filter(|a| !a.bots.is_empty());
    let base = if !explicit.is_empty() {
        Some(explicit.to_vec())
    } else if repo.is_some() {
        repo.clone()
    } else {
        personal.as_ref().map(|a| a.bots.clone())
    };
    let mut selection = Selection {
        base,
        repo,
        warnings,
        waiver,
        ..Selection::default()
    };
    let labeled = selection.read_labels(ctx, &pull.labels).await?;
    if let Some(personal) = &personal {
        selection.mirror(ctx, personal, &labeled);
    }
    Ok(selection)
}

/// The repository's list and the personal one for the pull request `pull`.
async fn lists<F: Forge>(
    ctx: &Ctx<'_, F>,
    pull: &Pull,
    warnings: &mut Vec<String>,
) -> Result<(RepoReady, Option<Active>)> {
    let config = ctx.config;
    let active = config.active_bots(Some(ctx.pr))?;
    known(&config.bots, &active.bots)
        .with_context(|| format!("ready.bots of the {} configuration", active.source.as_str()))?;
    if active.source == Source::Repo {
        let repo = RepoReady {
            bots: Some(active.bots),
            ..RepoReady::default()
        };
        Ok((repo, None))
    } else {
        Ok((repo_ready(ctx, pull, warnings).await?, Some(active)))
    }
}

/// Why `pull` waits for no bot, by the loaded configuration or that of the
/// repository.
pub async fn waiver<F: Forge>(ctx: &Ctx<'_, F>, pull: &Pull) -> Result<Option<String>> {
    match ctx.config.ready.waiver(pull) {
        Some(waiver) => Ok(Some(waiver)),
        None => Ok(repo_ready(ctx, pull, &mut Vec::new()).await?.waiver),
    }
}

/// Whether the loaded configuration or that of the repository says that the
/// repository brings `pull` up to date with its base by itself.
pub async fn updates_branches<F: Forge>(ctx: &Ctx<'_, F>, pull: &Pull) -> Result<bool> {
    Ok(ctx.config.ready.updates_branches
        || repo_ready(ctx, pull, &mut Vec::new())
            .await?
            .updates_branches)
}

impl Selection {
    /// Reads the labels that switch bots; returns the bots that have one,
    /// whether it counts or not.
    async fn read_labels<F: Forge>(
        &mut self,
        ctx: &Ctx<'_, F>,
        labels: &[String],
    ) -> Result<BTreeSet<String>> {
        let mut labeled = BTreeSet::new();
        for label in labels {
            let Some((name, on)) = ctx.config.ready.switch_of(label) else {
                continue;
            };
            if !ctx.config.bots.get(name).is_some_and(|s| s.enabled) {
                self.warnings.push(format!(
                    "{label} switches nothing: no bot {name} is enabled"
                ));
                continue;
            }
            labeled.insert(name.to_owned());
            // Anyone who can triage could add a label.
            let trusted = match ctx.forge.label_added_by(ctx.pr, label).await? {
                Some(login) => ctx.forge.may_write(ctx.pr, &login).await?,
                None => false,
            };
            if !trusted {
                self.warnings.push(format!(
                    "{label} switches nothing: no one with write access added it"
                ));
            } else if on {
                self.on.insert(name.to_owned());
            } else {
                self.off.insert(name.to_owned());
                if self.in_base(name) {
                    self.warnings.push(format!(
                        "{label} switches off {name}, which the pull request waits for otherwise"
                    ));
                }
            }
        }
        Ok(labeled)
    }

    /// Plans the labels that make the repository's list `personal` for the
    /// pull request, for each bot without a label in `labeled`.
    fn mirror<F>(&mut self, ctx: &Ctx<'_, F>, personal: &Active, labeled: &BTreeSet<String>) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let ready = &ctx.config.ready;
        let source = personal.source.as_str();
        let unlabeled = |name: &&String| !labeled.contains(*name);
        for name in personal.bots.iter().filter(|n| !repo.contains(n)) {
            if unlabeled(&name)
                && let Some(label) = ready.label(name, true)
            {
                self.on.insert(name.clone());
                self.add.push(label);
            }
        }
        for name in repo.iter().filter(|n| !personal.bots.contains(n)) {
            if unlabeled(&name)
                && let Some(label) = ready.label(name, false)
            {
                self.off.insert(name.clone());
                self.warnings.push(format!(
                    "{name} is in ready.bots of the repository, but not in your {source} \
                     list: {label} switches it off"
                ));
                self.add.push(label);
            }
        }
    }

    fn in_base(&self, name: &str) -> bool {
        self.base
            .as_ref()
            .is_some_and(|b| b.iter().any(|n| n == name))
    }
}

/// Reads `ready` of the repository configuration of the base branch of
/// `pull`. For `rlp gate`, the loaded configuration has it already.
async fn repo_ready<F: Forge>(
    ctx: &Ctx<'_, F>,
    pull: &Pull,
    warnings: &mut Vec<String>,
) -> Result<RepoReady> {
    if ctx.config.active_files.loaded.is_some() {
        return Ok(RepoReady::default());
    }
    let Some(text) = ctx.forge.file_at(ctx.pr, REPO_FILE, &pull.base).await? else {
        return Ok(RepoReady::default());
    };
    let origin = format!("{REPO_FILE} of {}", pull.base);
    let table: Table = text
        .parse()
        .with_context(|| format!("can't parse {origin}"))?;
    let list = |key: &str| -> Result<Vec<String>> {
        let value = table.get("ready").and_then(|ready| ready.get(key));
        let list = value.map(|value| Value::try_into(value.clone()));
        let list = list.transpose();
        Ok(list
            .with_context(|| format!("{origin}: ready.{key} must be a list of names"))?
            .unwrap_or_default())
    };
    let waivers = ReadyConfig {
        waive_authors: list("waive_authors")?,
        waive_branches: list("waive_branches")?,
        ..ctx.config.ready.clone()
    };
    let (known, unknown): (Vec<String>, Vec<String>) = list("bots")?
        .into_iter()
        .partition(|name| ctx.config.bots.get(name).is_some_and(|s| s.enabled));
    for name in unknown {
        warnings.push(format!(
            "{origin} names the bot {name}, which isn't enabled here; it is left out"
        ));
    }
    let updates = table
        .get("ready")
        .and_then(|ready| ready.get("updates_branches"));
    let updates_branches = updates
        .map(|value| Value::try_into(value.clone()))
        .transpose()
        .with_context(|| format!("{origin}: ready.updates_branches must be true or false"))?
        .unwrap_or_default();
    Ok(RepoReady {
        bots: (!known.is_empty()).then_some(known),
        waiver: waivers.waiver(pull),
        updates_branches,
    })
}
