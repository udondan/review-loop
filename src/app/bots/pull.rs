//! The bots of a pull request, and switching them with its labels.

use anyhow::{Context, Result};

use super::{Activity, BotList, Change, review};
use crate::app::Ctx;
use crate::app::selection::{Selection, select};
use crate::config::Config;
use crate::config::active::Source;
use crate::forge::Forge;

/// Sets in `list` which bots `selection` chose for a pull request.
fn chosen(list: &mut BotList, config: &Config, selection: &Selection) {
    if selection.repo.is_some() {
        list.source = Source::Repo;
        list.file = None;
    }
    for entry in &mut list.bots {
        let name = entry.bot.as_str();
        let base = selection.base.as_ref();
        entry.label = selection.on.contains(name) || selection.is_off(name);
        entry.active = if selection.is_off(name) {
            Activity::Off
        } else if selection.on.contains(name) || base.is_some_and(|b| b.iter().any(|n| n == name)) {
            Activity::On
        } else if base.is_some() {
            Activity::Off
        } else if config.bots[name].ready.required == Some(true) {
            Activity::On
        } else {
            Activity::Auto
        };
    }
}

/// Sets in `list` the bots the pull request of `ctx` waits for, adds the
/// labels that make up for a personal list that differs from the
/// repository's, and how each bot reviewed it.
pub async fn for_pull<F: Forge>(ctx: &Ctx<'_, F>, list: &mut BotList) -> Result<()> {
    let pull = ctx.forge.pull(ctx.pr).await?;
    let selection = select(ctx, &[], &pull).await?;
    chosen(list, ctx.config, &selection);
    (_, list.warnings) = selection.apply(ctx, false).await;
    review(ctx, list).await
}

/// Switches bots for the pull request of `ctx` with its labels: on adds the
/// label that switches a bot on and removes the one that switches it off,
/// off the other way round. A reset removes every label that switches a
/// bot.
pub async fn switch<F: Forge>(ctx: &Ctx<'_, F>, change: Change<'_>) -> Result<()> {
    let ready = &ctx.config.ready;
    let (names, on) = match change {
        Change::On(names) => (names, true),
        Change::Off(names) => (names, false),
        Change::Reset => {
            let pull = ctx.forge.pull(ctx.pr).await?;
            for label in pull.labels.iter().filter(|l| ready.switch_of(l).is_some()) {
                ctx.forge.remove_label(ctx.pr, label).await?;
            }
            return Ok(());
        }
    };
    crate::app::ready::known(&ctx.config.bots, names)?;
    for name in names {
        let kind = if on { "on" } else { "off" };
        let label = ready.label(name, on).with_context(|| {
            format!("no label switches a bot {kind}: ready.{kind}_label is empty")
        })?;
        ctx.forge.add_label(ctx.pr, &label).await?;
        if let Some(other) = ready.label(name, !on) {
            ctx.forge.remove_label(ctx.pr, &other).await?;
        }
    }
    Ok(())
}
