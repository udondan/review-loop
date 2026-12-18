//! The commands that answer findings, independent of the forge.

pub mod bots;
mod check;
mod finding;
pub mod gate;
mod local;
mod matching;
pub mod merge;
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
use std::time::Duration;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use tokio::time::Instant;

use crate::bots::{Bots, Place};
use crate::config::Config;
use crate::forge::{Forge, Thread};
use crate::pr_ref::PrRef;
use crate::store::{self, Entry, Kind, Store, VERSION};

pub use check::{Checked, Report, check, check_new};
pub use finding::FindingId;
use finding::{Finding, missing, part_of};

/// What a command works on.
#[derive(Debug)]
pub struct Ctx<'a, F> {
    pub forge: &'a F,
    pub store: &'a Store,
    pub config: &'a Config,
    pub pr: &'a PrRef,
}

/// What a finding is answered with.
#[derive(Debug, Clone, Copy)]
enum Answer<'a> {
    Rejected {
        reason: &'a str,
    },
    Fixed {
        sha: &'a str,
        note: Option<&'a str>,
        /// Whether `sha` was given and has to be checked.
        given: bool,
    },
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

fn entry(config: &Config, finding: &Finding, answer: Answer<'_>) -> Entry {
    let comment = finding.comment();
    let author = comment.author.clone().unwrap_or_else(|| "ghost".to_owned());
    let bot = Bots::new(&config.bots)
        .author(comment)
        .map(|(name, _)| name.to_owned());
    let source = finding.source();
    let (path, line) = finding.place();
    let (kind, reason, fixed_sha) = match answer {
        Answer::Rejected { reason } => (Kind::Rejected, Some(reason.to_owned()), None),
        Answer::Fixed { sha, note, .. } => {
            (Kind::Fixed, note.map(str::to_owned), Some(sha.to_owned()))
        }
    };
    Entry {
        v: VERSION,
        id: finding.id(),
        source,
        kind,
        bot,
        author,
        url: comment.url.clone(),
        path,
        line,
        commit: comment.commit.clone(),
        finding: finding.text().to_owned(),
        reason,
        fixed_sha,
        same_as: None,
        rule: None,
        at: Timestamp::now(),
    }
}

/// Answers a finding on the pull request, resolves its thread and records it.
async fn answer<F: Forge>(ctx: &Ctx<'_, F>, id: FindingId, answer: Answer<'_>) -> Result<Entry> {
    // Under the lock, `watch` can't answer the finding in the meantime.
    let _lock = ctx.store.lock(ctx.pr).await?;
    not_recorded(ctx.store, ctx.pr, id)?;
    let finding = find(ctx, id).await?;
    if let Answer::Fixed {
        sha, given: true, ..
    } = answer
    {
        check_fix(ctx, &finding, sha).await?;
    }
    let replies = &ctx.config.replies;
    let reply = match answer {
        Answer::Rejected { reason } => replies.rejected(reason),
        Answer::Fixed { sha, note, .. } => replies.fixed(sha, note),
    };
    post_reply(ctx, &finding, &reply).await?;
    resolve(ctx, &finding).await?;
    let entry = entry(ctx.config, &finding, answer);
    ctx.store.append(ctx.pr, &entry)?;
    Ok(entry)
}

/// How often [`check_fix`] reads the commits again while it waits for a
/// pushed one.
const POLL: Duration = Duration::from_secs(1);

/// Fails unless `sha` is a commit of the pull request that does not come
/// before the commit `finding` was raised on, if that is still one of it.
/// Waits `fixed.wait_secs` for it: GitHub adds a pushed commit with a delay.
async fn check_fix<F: Forge>(ctx: &Ctx<'_, F>, finding: &Finding, sha: &str) -> Result<()> {
    let wait = Duration::from_secs(ctx.config.fixed.wait_secs);
    let start = Instant::now();
    let in_pr = |commits: &[String], sha: &str| {
        commits
            .iter()
            .position(|c| !sha.is_empty() && c.starts_with(sha))
    };
    let (commits, fix) = loop {
        let commits = ctx.forge.commits(ctx.pr).await?;
        if let Some(fix) = in_pr(&commits, sha) {
            break (commits, fix);
        }
        let left = wait.saturating_sub(start.elapsed());
        if sha.is_empty() || wait.is_zero() {
            bail!("commit {sha} is not in {}", ctx.pr);
        }
        if left.is_zero() {
            bail!(
                "commit {sha} is not in {}, also not after {} s; push it first",
                ctx.pr,
                wait.as_secs()
            );
        }
        tokio::time::sleep(left.min(POLL)).await;
    };
    let position = |sha: &str| in_pr(&commits, sha);
    if let Some(raised) = finding.comment().commit.as_deref()
        && position(raised).is_some_and(|raised| fix < raised)
    {
        bail!("commit {sha} comes before {raised}, on which the finding was raised");
    }
    Ok(())
}

/// Resolves the thread of `finding`, if it has one.
async fn resolve<F: Forge>(ctx: &Ctx<'_, F>, finding: &Finding) -> Result<()> {
    // Always: the thread may have been reopened since it was read.
    if let Finding::Thread(thread) = finding {
        ctx.forge.resolve_thread(&thread.id).await?;
    }
    Ok(())
}

/// Replies to `finding`, without resolving its thread.
async fn post_reply<F: Forge>(ctx: &Ctx<'_, F>, finding: &Finding, reply: &str) -> Result<()> {
    match finding {
        Finding::Thread(_) => {
            let id = finding.comment().id;
            ctx.forge.reply_in_thread(ctx.pr, id, reply).await
        }
        Finding::Comment(comment) => {
            let body = ctx.config.replies.comment(&comment.url, reply);
            ctx.forge.post_comment(ctx.pr, &body).await.map(drop)
        }
        Finding::Part { comment, part, .. } => {
            let body = ctx.config.replies.part(&comment.url, &part.text, reply);
            ctx.forge.post_comment(ctx.pr, &body).await.map(drop)
        }
    }
}

/// Rejects the finding `id` with `reason`.
pub async fn reject<F: Forge>(ctx: &Ctx<'_, F>, id: FindingId, reason: &str) -> Result<Entry> {
    let reason = reason.trim();
    if reason.is_empty() {
        bail!("the reason is empty");
    }
    answer(ctx, id, Answer::Rejected { reason }).await
}

/// Marks the finding `id` as fixed in `sha`. By default that is the commit
/// checked out at `cwd`, if that is a checkout of the branch of the pull
/// request, else the head of the pull request. With `amend`, corrects the
/// commit of a recorded fix instead.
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
    if amend {
        return amend_fix(ctx, id, &sha, note, given).await;
    }
    let answer = Answer::Fixed {
        sha: &sha,
        note,
        given,
    };
    self::answer(ctx, id, answer).await
}

/// Corrects the commit of the recorded fix of `id` to `sha`, checked if it
/// was `given`, and replies with the correction.
async fn amend_fix<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: FindingId,
    sha: &str,
    note: Option<&str>,
    given: bool,
) -> Result<Entry> {
    let _lock = ctx.store.lock(ctx.pr).await?;
    let entries = ctx.store.load(ctx.pr)?;
    let Some(recorded) = store::find(&entries, &id.to_string()).filter(|e| e.kind == Kind::Fixed)
    else {
        bail!("finding {id} is not recorded as fixed");
    };
    let finding = find(ctx, id).await?;
    if given {
        check_fix(ctx, &finding, sha).await?;
    }
    let wrong = recorded.fixed_sha.as_deref().unwrap_or("-");
    let reply = ctx.config.replies.amended(sha, wrong, note);
    post_reply(ctx, &finding, &reply).await?;
    let entry = Entry {
        fixed_sha: Some(sha.to_owned()),
        reason: note.map(str::to_owned).or_else(|| recorded.reason.clone()),
        at: Timestamp::now(),
        ..recorded.clone()
    };
    ctx.store.append(ctx.pr, &entry)?;
    Ok(entry)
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
