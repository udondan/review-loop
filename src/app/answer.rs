//! Answering a finding on the pull request and recording the answer.

use std::time::Duration;

use anyhow::{Result, bail};
use jiff::Timestamp;
use tokio::time::Instant;

use super::finding::{Finding, FindingId};
use super::{Ctx, find, not_recorded};
use crate::bots::Bots;
use crate::config::Config;
use crate::forge::Forge;
use crate::store::{self, Entry, Kind, VERSION};

/// What a finding is answered with.
#[derive(Debug, Clone, Copy)]
pub(super) enum Answer<'a> {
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

pub(super) fn entry(config: &Config, finding: &Finding, answer: Answer<'_>) -> Entry {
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
pub(super) async fn answer<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: FindingId,
    answer: Answer<'_>,
) -> Result<Entry> {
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

/// Whether `sha` came into the pull request with its base branch, as when a
/// release branch is built anew on top of a fix. Fails if it can't be the
/// fix: the commit that `finding` was raised on has it already or, where the
/// finding names none, it is older than the finding.
async fn in_base<F: Forge>(ctx: &Ctx<'_, F>, finding: &Finding, sha: &str) -> Result<bool> {
    // The forge would take the name of a branch too.
    if sha.is_empty() || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let head = ctx.forge.pull(ctx.pr).await?.head;
    if !ctx.forge.contains(ctx.pr, &head, sha).await? {
        return Ok(false);
    }
    let comment = finding.comment();
    match comment.commit.as_deref() {
        Some(raised) => {
            if ctx.forge.contains(ctx.pr, raised, sha).await? {
                bail!("commit {sha} comes before {raised}, on which the finding was raised");
            }
        }
        None => {
            if ctx.forge.commit_time(ctx.pr, sha).await? < comment.created_at {
                bail!("commit {sha} is older than the finding");
            }
        }
    }
    Ok(true)
}

/// Fails unless `sha` is a commit of the pull request, or of its base branch
/// and in its head, that does not come before the commit `finding` was
/// raised on, if that is still known.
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
        if in_base(ctx, finding, sha).await? {
            return Ok(());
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
pub(super) async fn resolve<F: Forge>(ctx: &Ctx<'_, F>, finding: &Finding) -> Result<()> {
    // Always: the thread may have been reopened since it was read.
    if let Finding::Thread(thread) = finding {
        ctx.forge.resolve_thread(&thread.id).await?;
    }
    Ok(())
}

/// Replies to `finding`, without resolving its thread.
pub(super) async fn post_reply<F: Forge>(
    ctx: &Ctx<'_, F>,
    finding: &Finding,
    reply: &str,
) -> Result<()> {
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

/// Corrects how the finding `id` was answered: a fix to another commit, a
/// rejection to a fix or to another reason. Replies with the new answer.
pub(super) async fn amend<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: FindingId,
    answer: Answer<'_>,
) -> Result<Entry> {
    let _lock = ctx.store.lock(ctx.pr).await?;
    let entries = ctx.store.load(ctx.pr)?;
    let Some(recorded) = store::find(&entries, &id.to_string()) else {
        bail!("finding {id} is not recorded");
    };
    if matches!(answer, Answer::Rejected { .. }) && recorded.kind != Kind::Rejected {
        bail!("finding {id} is not recorded as rejected");
    }
    let finding = find(ctx, id).await?;
    let replies = &ctx.config.replies;
    let (reply, kind, reason, fixed_sha) = match answer {
        Answer::Rejected { reason } => (
            replies.rejected(reason),
            Kind::Rejected,
            Some(reason.to_owned()),
            None,
        ),
        Answer::Fixed { sha, note, given } => {
            if given {
                check_fix(ctx, &finding, sha).await?;
            }
            let note_text = note.map(str::to_owned);
            let (reply, reason) = match recorded.kind {
                Kind::Fixed => {
                    let wrong = recorded.fixed_sha.as_deref().unwrap_or("-");
                    let reply = replies.amended(sha, wrong, note);
                    (reply, note_text.or_else(|| recorded.reason.clone()))
                }
                // The reason of the rejection says nothing about the fix.
                Kind::Rejected => (replies.fixed(sha, note), note_text),
            };
            (reply, Kind::Fixed, reason, Some(sha.to_owned()))
        }
    };
    post_reply(ctx, &finding, &reply).await?;
    resolve(ctx, &finding).await?;
    let entry = Entry {
        kind,
        reason,
        fixed_sha,
        // It has an answer of its own now.
        same_as: None,
        rule: None,
        at: Timestamp::now(),
        ..recorded.clone()
    };
    ctx.store.append(ctx.pr, &entry)?;
    Ok(entry)
}
