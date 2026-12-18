//! Waives bots for a pull request with the label that switches them off, so
//! every later command and the commit status gate go on without them.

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

/// Adds the label that switches each of `bots` off to the pull request,
/// and removes the one that switches it on; with `drop`, removes the label
/// that switches it off.
pub async fn waive<F: Forge>(ctx: &Ctx<'_, F>, bots: &[String], drop: bool) -> Result<Vec<Waived>> {
    let ready = &ctx.config.ready;
    if ready.off_label.is_empty() {
        bail!("no bot can be waived: ready.off_label is empty");
    }
    known(&ctx.config.bots, bots)?;
    let mut done = Vec::new();
    for bot in bots {
        let label = ready.off_label.replace("{bot}", bot);
        if drop {
            ctx.forge.remove_label(ctx.pr, &label).await?;
        } else {
            ctx.forge.add_label(ctx.pr, &label).await?;
            if let Some(on) = ready.label(bot, true) {
                ctx.forge.remove_label(ctx.pr, &on).await?;
            }
        }
        done.push(Waived {
            bot: bot.clone(),
            label,
            waived: !drop,
        });
    }
    Ok(done)
}
