//! `rlp merge`: merges a pull request, but only if it is ready.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;

use super::{Hub, ReadyArgs, one_line, print_readiness};
use crate::app::merge::Outcome;
use crate::app::{self, Ctx};
use crate::config::MergeChoice;
use crate::forge::MergeMessage;

/// The arguments of `merge`.
#[derive(Debug, Args)]
pub struct MergeArgs {
    #[command(flatten)]
    pub ready: ReadyArgs,
    /// auto, squash, merge or rebase. Default: `merge.method`.
    #[arg(long)]
    pub method: Option<MergeChoice>,
    /// The subject of the merge commit. Default: the forge's. Not with
    /// rebase.
    #[arg(long, allow_hyphen_values = true)]
    pub subject: Option<String>,
    /// Read the body of the merge commit from this file. Default: the
    /// forge's. Not with rebase.
    #[arg(long, value_name = "FILE")]
    pub body_file: Option<PathBuf>,
    /// Only check the readiness and the method, and print the method; merge
    /// nothing. GitHub may still refuse the merge, for example for its branch
    /// protection.
    #[arg(long)]
    pub dry_run: bool,
}

/// Merges a pull request if it is ready; fails with [`NotMerged`] if it
/// did not.
pub(super) async fn merge(
    args: &MergeArgs,
    json: bool,
    ctx: &Ctx<'_, Hub>,
    out: &mut dyn Write,
) -> Result<()> {
    let body = match &args.body_file {
        Some(file) => Some(
            std::fs::read_to_string(file)
                .with_context(|| format!("can't read {}", file.display()))?,
        ),
        None => None,
    };
    let ready = &args.ready;
    let options = app::merge::Options {
        ready: app::ready::Options {
            bots: &ready.bot,
            clean_streak: &ready.clean_streak,
            max_reviews: &ready.max_reviews,
            waive: &ready.waive,
            ..Default::default()
        },
        method: args.method,
        message: MergeMessage {
            subject: args.subject.as_deref(),
            body: body.as_deref(),
        },
        dry_run: args.dry_run,
    };
    let merge = app::merge::merge(ctx, &options).await?;
    if json {
        writeln!(out, "{}", serde_json::to_string(&merge)?)?;
    } else {
        print_readiness(&merge.readiness, false, out)?;
        let method = merge.method.map_or("-", |m| m.as_str());
        let line = match merge.outcome {
            Outcome::Merged => format!(
                "MERGED {method} {}",
                merge.sha.as_deref().unwrap_or_default()
            ),
            Outcome::DryRun => format!("WOULD_MERGE {method} {}", merge.readiness.head),
            Outcome::NotReady => "NOT_MERGED not ready".to_owned(),
            Outcome::Refused => format!(
                "NOT_MERGED {}",
                merge.message.as_deref().unwrap_or_default()
            ),
        };
        writeln!(out, "{}", one_line(&line))?;
    }
    if merge.outcome.merged() {
        Ok(())
    } else {
        Err(NotMerged.into())
    }
}

/// The pull request was not merged; `merge` printed why.
#[derive(Debug)]
pub struct NotMerged;

impl std::fmt::Display for NotMerged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the pull request was not merged")
    }
}

impl std::error::Error for NotMerged {}
