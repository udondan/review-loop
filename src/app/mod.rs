//! The commands that answer findings, independent of the forge.

mod answer;
pub mod bots;
mod check;
mod finding;
pub mod gate;
mod local;
mod matching;
pub mod merge;
mod missing;
pub mod ready;
pub mod report;
pub mod request;
mod rerun;
pub mod rounds;
pub mod selection;
pub mod status;
pub mod waive;
pub mod watch;

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::bots::{Bots, Place};
use crate::config::Config;
use crate::forge::{Forge, Thread};
use crate::pr_ref::PrRef;
use crate::store::{self, Entry, Kind, Store};

use answer::{Answer, entry};
pub use check::{Checked, Report, check, check_new};
pub use finding::FindingId;
use finding::{Finding, missing, part_of};
pub(crate) use local::GIT_VARS;

/// What a command works on.
#[derive(Debug)]
pub struct Ctx<'a, F> {
    pub forge: &'a F,
    pub store: &'a Store,
    pub config: &'a Config,
    pub pr: &'a PrRef,
}

/// Finds the finding `id`: the first comment of a review thread or a comment
/// on the conversation, or a part of a comment or review.
async fn find<F: Forge>(ctx: &Ctx<'_, F>, id: FindingId) -> Result<Finding> {
    let bots = Bots::new(&ctx.config.bots);
    if id.part.is_none() {
        let threads = ctx.forge.review_threads(ctx.pr).await?;
        if let Some(thread) = threads
            .into_iter()
            .find(|t| t.comments.first().is_some_and(|c| c.id == id.comment))
        {
            return Ok(Finding::Thread(thread));
        }
    }
    let comments = ctx.forge.issue_comments(ctx.pr).await?;
    if id.part.is_none() {
        return comments
            .into_iter()
            .find(|c| c.id == id.comment)
            .map(Finding::Comment)
            .ok_or_else(|| missing(ctx.pr, id));
    }
    if let Some(finding) = part_of(bots, &comments, Place::IssueComments, id) {
        return Ok(finding);
    }
    let reviews = ctx.forge.reviews(ctx.pr).await?;
    part_of(bots, &reviews, Place::Reviews, id).ok_or_else(|| missing(ctx.pr, id))
}

fn not_recorded(store: &Store, pr: &PrRef, id: FindingId) -> Result<()> {
    not_in(&store.load(pr)?, id)
}

fn not_in(entries: &[Entry], id: FindingId) -> Result<()> {
    if let Some(entry) = store::find(entries, &id.to_string()) {
        let kind = match entry.kind {
            Kind::Rejected => "rejected",
            Kind::Fixed => "fixed",
        };
        bail!("finding {id} is already recorded as {kind}");
    }
    Ok(())
}

/// Rejects the finding `id` with `reason`. With `amend`, replaces the reason
/// of a recorded rejection instead.
pub async fn reject<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: FindingId,
    reason: &str,
    amend: bool,
) -> Result<Entry> {
    let reason = reason.trim();
    if reason.is_empty() {
        bail!("the reason is empty");
    }
    let answer = Answer::Rejected { reason };
    if amend {
        return answer::amend(ctx, id, answer).await;
    }
    answer::answer(ctx, id, answer).await
}

/// Marks the finding `id` as fixed in `sha`. By default that is the commit
/// checked out at `cwd`, if that is a checkout of the branch of the pull
/// request, else the head of the pull request. With `amend`, corrects the
/// commit of a recorded fix or turns a recorded rejection into a fix instead.
pub async fn fixed<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: FindingId,
    (sha, note): (Option<&str>, Option<&str>),
    amend: bool,
    cwd: &Path,
) -> Result<Entry> {
    if !amend {
        not_recorded(ctx.store, ctx.pr, id)?;
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    let (sha, given) = if let Some(sha) = sha {
        (sha.trim().to_owned(), true)
    } else {
        let pull = ctx.forge.pull(ctx.pr).await?;
        // Right after a push, GitHub may still name the commit before. A
        // branch of a fork is not the one of that name in a checkout here.
        let local = if pull.fork {
            None
        } else {
            local::head(cwd, ctx.pr, &pull.branch).await
        };
        match local {
            // The head needs no check: GitHub lists only 250 commits.
            Some(local) => {
                let given = local != pull.head;
                (local, given)
            }
            None => (pull.head, false),
        }
    };
    let answer = Answer::Fixed {
        sha: &sha,
        note,
        given,
    };
    if amend {
        return answer::amend(ctx, id, answer).await;
    }
    answer::answer(ctx, id, answer).await
}

/// Records findings that were rejected by hand, without writing to the pull
/// request. The reason of a thread is `reason` or the last reply of the
/// current user in it; any other finding needs `reason`.
/// Findings that are already recorded are left as they are.
pub async fn record<F: Forge>(
    ctx: &Ctx<'_, F>,
    ids: &[FindingId],
    reason: Option<&str>,
) -> Result<Vec<Entry>> {
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    let recorded = ctx.store.load(ctx.pr)?;
    let mut me = None;
    let mut entries = Vec::new();
    for &id in ids {
        if store::find(&recorded, &id.to_string()).is_some()
            || entries.iter().any(|e: &Entry| e.id == id.to_string())
        {
            continue;
        }
        let finding = find(ctx, id).await?;
        let reason = match (reason, &finding) {
            (Some(reason), _) => reason.to_owned(),
            (None, Finding::Thread(thread)) => {
                if me.is_none() {
                    me = Some(ctx.forge.current_user().await?);
                }
                own_reply(thread, me.as_deref().unwrap_or_default())
                    .with_context(|| format!("thread {id} has no reply of yours; give --reason"))?
            }
            (None, _) => bail!("finding {id} is not in a thread; give --reason"),
        };
        entries.push(entry(
            ctx.config,
            &finding,
            Answer::Rejected { reason: &reason },
        ));
    }
    // Only a valid batch is stored, so a failed command records nothing.
    for entry in &entries {
        ctx.store.append(ctx.pr, entry)?;
    }
    Ok(entries)
}

/// The last reply of `me` in a thread.
fn own_reply(thread: &Thread, me: &str) -> Option<String> {
    thread.comments[1..]
        .iter()
        .rev()
        .find(|c| {
            c.author
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(me))
        })
        .map(|c| c.body.trim().to_owned())
}
