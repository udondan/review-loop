//! `rlp waive`: waives bots for a pull request with a label.

use std::io::Write;

use anyhow::Result;

use super::{Env, ctx, github, one_line};
use crate::app::waive::Waived;
use crate::config::Config;
use crate::pr_ref::PrRef;
use crate::store::Store;

/// Runs `rlp waive` and prints the bots it waived or no longer waives.
pub(super) async fn waive(
    (pr, bots, drop): (&PrRef, &[String], bool),
    json: bool,
    env: &Env,
    (config, store): (&Config, &Store),
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let forge = github(env, config, store).await?;
    let waived = crate::app::waive::waive(&ctx(&forge, store, config, pr), bots, drop).await?;
    print(&waived, json, out)
}

fn print(waived: &[Waived], json: bool, out: &mut dyn Write) -> Result<()> {
    for waived in waived {
        if json {
            writeln!(out, "{}", serde_json::to_string(waived)?)?;
        } else {
            let state = if waived.waived { "WAIVED" } else { "UNWAIVED" };
            writeln!(out, "{state} {} {}", waived.bot, one_line(&waived.label))?;
        }
    }
    Ok(())
}
