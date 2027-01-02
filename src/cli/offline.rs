//! The commands that read no pull request from GitHub, or only to show it.

use std::io::Write;

use anyhow::Result;

use super::{Cli, Command, Env};
use crate::config::Config;
use crate::store::Store;

/// Runs a command that reads no pull request from GitHub.
pub(super) async fn execute(
    command: &Command,
    cli: &Cli,
    env: &Env,
    (config, store): (&Config, &Store),
    out: &mut (dyn Write + Send),
) -> Result<()> {
    match command {
        Command::Mcp => crate::mcp::serve(cli.config.clone(), env.clone()).await,
        Command::Overview(args) => super::overview::execute(args, (cli, env), store, out).await,
        Command::Open { pr } => {
            crate::cmux::open::open(pr.as_ref(), env, cli.config.as_deref(), store).await
        }
        Command::Plugin(command) => crate::plugin::execute(command, cli.json, env, out).await,
        Command::List { pr } => super::print(&store.load(pr)?, None, cli.json, out),
        Command::Recent => super::recent::recent(store, cli.json, out),
        Command::Rule(command) => super::rule::execute(command, config, store, cli.json, out),
        Command::Bots(args) => {
            super::bots::execute(args, env, (config, store), cli.json, out).await
        }
        // `rlp agent-instructions`, the only other command `execute` leaves.
        _ => super::write_text(super::agent_instructions(), out),
    }
}
