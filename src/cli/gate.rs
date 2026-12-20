//! `rlp gate`: the readiness of a pull request as a commit status.

use std::io::Write;

use anyhow::Result;
use clap::Args;

use super::{
    Cli, Env, ctx, github, github_as, limit, one_line, print_asked, print_readiness, streak,
    user_file,
};
use crate::app;
use crate::config::{Config, REPO_FILE};
use crate::forge::Forge;
use crate::pr_ref::PrRef;
use crate::store::Store;

/// The arguments of `gate`.
#[derive(Debug, Args)]
pub struct GateArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub pr: PrRef,
    /// The required bots, by name. Default: ready.bots of the repository
    /// configuration, else every bot that took part, unless its
    /// configuration says otherwise.
    #[arg(long, value_delimiter = ',')]
    pub bot: Vec<String>,
    /// How many reviews of the head a bot needs, as bot=n. Repeatable.
    #[arg(long, value_parser = streak)]
    pub clean_streak: Vec<(String, u32)>,
    /// How many reviews of the pull request a bot gets at most, as bot=n.
    /// Repeatable.
    #[arg(long, value_parser = limit)]
    pub max_reviews: Vec<(String, u32)>,
    /// The bots not to wait for, by name.
    #[arg(long, value_delimiter = ',')]
    pub waive: Vec<String>,
    /// The context of the status; `{base}` is the base branch.
    #[arg(long, default_value = app::gate::DEFAULT_CONTEXT)]
    pub context: String,
    /// The link of the status, for example to the workflow run.
    #[arg(long)]
    pub target_url: Option<String>,
    /// Only print what the status would be; write nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Ask the required bots that are not done with the head for a review,
    /// as `request` does. With a token in `RLP_REQUEST_TOKEN`, they are asked
    /// with that one, for bots that ignore requests of other bots.
    #[arg(long)]
    pub request: bool,
}

/// Sets the status of the gate. The configuration of the repository comes
/// from its base branch, never from the pull request or the checkout.
pub(super) async fn gate(
    args: &GateArgs,
    cli: &Cli,
    env: &Env,
    (user_config, store): (&Config, &Store),
    out: &mut dyn Write,
) -> Result<()> {
    let forge = github(env, user_config, store).await?;
    let base = forge.pull(&args.pr).await?.base;
    let text = forge.file_at(&args.pr, REPO_FILE, &base).await?;
    let user = user_file(cli.config.as_deref(), env);
    let config = Config::load_for_gate(user, text.as_deref().map(|t| (base.as_str(), t)))?;
    let options = app::gate::Options {
        ready: app::ready::Options {
            bots: &args.bot,
            clean_streak: &args.clean_streak,
            max_reviews: &args.max_reviews,
            waive: &args.waive,
            ..Default::default()
        },
        context: &args.context,
        target_url: args.target_url.as_deref(),
        dry_run: args.dry_run,
        request: args.request,
        base: Some(&base),
    };
    // Only the requests use this token; the status keeps its author, which
    // branch protection may insist on.
    let by = match &env.request_token {
        Some(token) if args.request => Some(github_as(token.clone(), env, user_config, store)?),
        _ => None,
    };
    let by = by.as_ref().unwrap_or(&forge);
    let gate = app::gate::gate(&ctx(&forge, store, &config, &args.pr), by, &options).await?;
    if cli.json {
        writeln!(out, "{}", serde_json::to_string(&gate)?)?;
        return Ok(());
    }
    if let Some(readiness) = &gate.readiness {
        print_readiness(readiness, None, out)?;
    }
    let line = match &gate.status {
        Some(status) => format!(
            "GATE {} {} {} {}",
            status.state.as_str(),
            gate.outcome.as_str(),
            status.context,
            status.description
        ),
        None => format!("GATE - {} {}", gate.outcome.as_str(), gate.sha),
    };
    print_asked(&gate.requested, false, out)?;
    writeln!(out, "{}", one_line(&line))?;
    Ok(())
}
