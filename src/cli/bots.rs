//! `rlp bots`: which bots are active, and switching them on and off.

use std::io::Write;

use anyhow::Result;
use clap::{Args, Subcommand};

use crate::app::bots::{self, BotList, Change, Scope};
use crate::config::Config;
use crate::pr_ref::PrRef;

/// The arguments of `bots`.
#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct BotsArgs {
    #[command(subcommand)]
    pub command: Option<BotsCommand>,
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    /// The local file counts only if a remote of the checkout is its
    /// repository. Default: the checkout.
    pub pr: Option<PrRef>,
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
    /// Remove the active bots from a file, so the next one decides.
    Reset {
        #[command(flatten)]
        to: Target,
    },
}

/// Which file a change is written to. Default: the local file if there is
/// one, else your configuration.
#[derive(Debug, Args)]
#[group(multiple = false)]
pub struct Target {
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

/// Runs `args` and prints the bots and whether each is active.
pub fn execute(args: &BotsArgs, config: &Config, json: bool, out: &mut dyn Write) -> Result<()> {
    let change = match &args.command {
        None => None,
        Some(BotsCommand::On { bots, to }) => Some((Change::On(bots), to)),
        Some(BotsCommand::Off { bots, to }) => Some((Change::Off(bots), to)),
        Some(BotsCommand::Reset { to }) => Some((Change::Reset, to)),
    };
    if let Some((change, to)) = change {
        bots::change(config, &[change], to.scope())?;
    }
    print(&bots::list(config, args.pr.as_ref())?, json, out)
}

fn print(list: &BotList, json: bool, out: &mut dyn Write) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(list)?)?;
        return Ok(());
    }
    match &list.file {
        Some(file) => writeln!(out, "SOURCE {} {}", list.source.as_str(), file.display())?,
        None => writeln!(out, "SOURCE {}", list.source.as_str())?,
    }
    for bot in &list.bots {
        writeln!(out, "{} {}", bot.active.as_str(), bot.bot)?;
    }
    Ok(())
}
