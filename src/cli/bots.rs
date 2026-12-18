//! `rlp bots`: which bots are active, and switching them on and off.

use std::io::Write;

use anyhow::Result;
use clap::{Args, Subcommand};

use super::Env;
use crate::app::bots::{self, BotList, Change, Scope};
use crate::config::Config;
use crate::pr_ref::PrRef;
use crate::store::Store;

/// The arguments of `bots`.
#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct BotsArgs {
    #[command(subcommand)]
    pub command: Option<BotsCommand>,
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    /// With it, the bots are those it waits for: `ready.bots` of the
    /// repository configuration of its base branch, if set, with its labels
    /// that switch bots on and off; the local file counts only if a remote
    /// of the checkout is its repository. Where your list differs from the
    /// repository's, the labels that make up for it are added. Each bot that
    /// is active or took part also shows how it reviewed the pull request.
    /// Default: the checkout.
    pub pr: Option<PrRef>,
    /// Take each part of the pull request that any rlp command read at most
    /// this many seconds ago from the store, without asking GitHub: its state,
    /// review threads, comments, reviews and checks. Older parts are read anew.
    /// What depends on the active bots is worked out from them now.
    #[arg(long, value_name = "SECONDS")]
    pub max_age: Option<u64>,
}

#[derive(Debug, Subcommand)]
pub enum BotsCommand {
    /// Make bots active.
    On {
        /// The bots, by name.
        #[arg(required = true, value_delimiter = ',')]
        bots: Vec<String>,
        #[command(flatten)]
        to: Target,
    },
    /// Make bots inactive.
    Off {
        /// The bots, by name.
        #[arg(required = true, value_delimiter = ',')]
        bots: Vec<String>,
        #[command(flatten)]
        to: Target,
    },
    /// Remove the active bots from a file, so the next one decides; with
    /// `--pr`, remove every label of the pull request that switches a bot.
    Reset {
        #[command(flatten)]
        to: Target,
    },
}

/// Where a change is written. Default: the local file if there is one,
/// else your configuration.
#[derive(Debug, Args)]
#[group(multiple = false)]
pub struct Target {
    /// The pull request, with labels that switch the bots for it alone, so
    /// the gate waits for the same bots: owner/repo#123,
    /// github:owner/repo#123 or its URL. Its bots are listed after.
    #[arg(long, value_name = "PR")]
    pub pr: Option<PrRef>,
    /// The file of the checkout, review-loop.toml in its git directory,
    /// which all its worktrees share.
    #[arg(long)]
    pub local: bool,
    /// Your configuration.
    #[arg(long)]
    pub global: bool,
}

impl Target {
    fn scope(&self) -> Option<Scope> {
        if self.local {
            Some(Scope::Local)
        } else if self.global {
            Some(Scope::Global)
        } else {
            None
        }
    }
}

/// Runs `args` and prints the bots and whether each is active, and, with a
/// pull request, how each reviewed it.
pub async fn execute(
    args: &BotsArgs,
    env: &Env,
    (config, store): (&Config, &Store),
    json: bool,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let change = match &args.command {
        None => None,
        Some(BotsCommand::On { bots, to }) => Some((Change::On(bots), to)),
        Some(BotsCommand::Off { bots, to }) => Some((Change::Off(bots), to)),
        Some(BotsCommand::Reset { to }) => Some((Change::Reset, to)),
    };
    let labeled = change.as_ref().and_then(|(_, to)| to.pr.as_ref());
    if let Some((change, to)) = change
        && to.pr.is_none()
    {
        bots::change(config, &[change], to.scope())?;
    }
    let Some(pr) = labeled.or(args.pr.as_ref()) else {
        return print(&bots::list(config, None)?, json, out);
    };
    let mut list = bots::list(config, Some(pr))?;
    let forge = super::github(env, config, store)
        .await?
        .max_age(super::seconds(args.max_age));
    let ctx = super::ctx(&forge, store, config, pr);
    if let Some((change, Target { pr: Some(_), .. })) = change {
        bots::switch(&ctx, change).await?;
    }
    bots::for_pull(&ctx, &mut list).await?;
    super::warn(list.warning.as_deref());
    for warning in &list.warnings {
        super::warn(Some(warning));
    }
    print(&list, json, out)
}

fn print(list: &BotList, json: bool, out: &mut (dyn Write + Send)) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(list)?)?;
        return Ok(());
    }
    match &list.file {
        Some(file) => writeln!(out, "SOURCE {} {}", list.source.as_str(), file.display())?,
        None => writeln!(out, "SOURCE {}", list.source.as_str())?,
    }
    for bot in &list.bots {
        let review = bot.review.as_ref().map_or_else(String::new, |review| {
            let rounds = &review.rounds;
            format!(
                " {} passed {}/{} pending {} findings {} open {}",
                review.state.as_str(),
                rounds.passed(),
                rounds.done(),
                rounds.pending,
                review.findings.total,
                review.findings.open
            ) + &review
                .max_reviews
                .map_or_else(String::new, |max| format!(" max_reviews {max}"))
        });
        let label = if bot.label { " label" } else { "" };
        writeln!(out, "{} {}{label}{review}", bot.active.as_str(), bot.bot)?;
    }
    Ok(())
}
