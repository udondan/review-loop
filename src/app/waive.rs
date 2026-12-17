//! Waives bots for a pull request with a label, so every later command and
//! the commit status gate go on without them.

use anyhow::{Result, bail};
use serde::Serialize;

use super::Ctx;
use super::ready::known;
use crate::forge::Forge;

/// A bot waived or no longer waived.
#[derive(Debug, Serialize)]
pub struct Waived {
    pub bot: String,
    /// The label that waives it.
    pub label: String,
    /// Whether the bot is waived now.
    pub waived: bool,
}

/// Adds the waive label of each of `bots` to the pull request, or removes it
/// with `drop`.
pub async fn waive<F: Forge>(ctx: &Ctx<'_, F>, bots: &[String], drop: bool) -> Result<Vec<Waived>> {
    let template = &ctx.config.ready.waive_label;
    if template.is_empty() {
        bail!("no bot can be waived: ready.waive_label is empty");
    }
    known(&ctx.config.bots, bots)?;
    let mut done = Vec::new();
    for bot in bots {
        let label = template.replace("{bot}", bot);
        if drop {
            ctx.forge.remove_label(ctx.pr, &label).await?;
        } else {
            ctx.forge.add_label(ctx.pr, &label).await?;
        }
        done.push(Waived {
            bot: bot.clone(),
            label,
            waived: !drop,
        });
    }
    Ok(done)
}
