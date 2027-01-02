//! How the findings of a pull request were handled: for a summary when it
//! is merged.

use anyhow::Result;
use serde::Serialize;

use super::Ctx;
use super::check::to_check;
use crate::bots::Bots;
use crate::forge::Forge;
use crate::store::{Entry, Kind};

/// How the findings of a pull request were handled.
#[derive(Debug, Serialize)]
pub struct Report {
    /// The web page of the pull request.
    pub url: Option<String>,
    /// `open`, `merged` or `closed`.
    pub state: &'static str,
    /// The commit it was merged with.
    pub merged: Option<String>,
    /// The recorded findings, in the order they were recorded.
    pub entries: Vec<Entry>,
    /// The open findings of bots that are not recorded.
    pub open: Vec<Open>,
    /// The bots a label waives: the pull request did not wait for them.
    pub waived: Vec<String>,
    /// The bots that wait for no pull request from a fork, as this one is.
    pub forks: Vec<String>,
    /// Why the pull request waits for no bot, by its author or branch:
    /// `author <login>` or `branch <name>`.
    pub waiver: Option<String>,
    pub counts: Counts,
}

/// An open finding of a bot that is not recorded.
#[derive(Debug, Serialize)]
pub struct Open {
    pub id: String,
    pub bot: Option<String>,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub url: String,
    /// What it says.
    pub finding: String,
}

/// How many findings were handled which way.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub fixed: usize,
    pub rejected: usize,
    pub repeat: usize,
    pub rule: usize,
    pub open: usize,
}

/// The report of the pull request of `ctx`.
pub async fn report<F: Forge>(ctx: &Ctx<'_, F>) -> Result<Report> {
    let pull = ctx.forge.pull(ctx.pr).await?;
    let entries = ctx.store.load(ctx.pr)?;
    let bots = Bots::new(&ctx.config.bots);
    let open: Vec<Open> = to_check(ctx, &entries, &[])
        .await?
        .iter()
        .map(|finding| {
            let comment = finding.comment();
            let (path, line) = finding.place();
            Open {
                id: finding.id(),
                bot: bots.author(comment).map(|(name, _)| name.to_owned()),
                path,
                line,
                url: comment.url.clone(),
                finding: finding.text().to_owned(),
            }
        })
        .collect();
    let mut counts = Counts {
        open: open.len(),
        ..Counts::default()
    };
    for entry in &entries {
        let count = match (entry.kind, &entry.rule, &entry.same_as) {
            (Kind::Fixed, _, _) => &mut counts.fixed,
            (Kind::Rejected, Some(_), _) => &mut counts.rule,
            (Kind::Rejected, None, Some(_)) => &mut counts.repeat,
            (Kind::Rejected, None, None) => &mut counts.rejected,
        };
        *count += 1;
    }
    let waived = ctx
        .config
        .bots
        .keys()
        .filter(|name| {
            ctx.config
                .ready
                .label(name, false)
                .is_some_and(|label| pull.labels.contains(&label))
        })
        .cloned()
        .collect();
    let forks = ctx
        .config
        .bots
        .iter()
        .filter(|(_, spec)| pull.fork && spec.ready.waive_forks)
        .map(|(name, _)| name.clone())
        .collect();
    let all_waived = super::selection::waiver(ctx, &pull).await?;
    let state = match (&pull.merged, pull.open) {
        (Some(_), _) => "merged",
        (None, true) => "open",
        (None, false) => "closed",
    };
    Ok(Report {
        url: pull.url,
        state,
        merged: pull.merged,
        entries,
        open,
        waived,
        forks,
        waiver: all_waived,
        counts,
    })
}
