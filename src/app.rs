//! The commands that answer findings, independent of the forge.

use anyhow::{Context, Result, bail};
use jiff::Timestamp;

use crate::bots::Bots;
use crate::config::Config;
use crate::forge::{Comment, Forge, Thread};
use crate::pr_ref::PrRef;
use crate::store::{self, Entry, Kind, Source, Store, VERSION};

/// What a command works on.
#[derive(Debug)]
pub struct Ctx<'a, F> {
    pub forge: &'a F,
    pub store: &'a Store,
    pub config: &'a Config,
    pub pr: &'a PrRef,
}

/// A finding on the pull request.
#[derive(Debug, Clone)]
enum Finding {
    /// A review thread, found by its first comment.
    Thread(Thread),
    /// A comment on the conversation.
    Comment(Comment),
}

impl Finding {
    fn comment(&self) -> &Comment {
        match self {
            Self::Thread(thread) => &thread.comments[0],
            Self::Comment(comment) => comment,
        }
    }
}

/// What a finding is answered with.
#[derive(Debug, Clone, Copy)]
enum Answer<'a> {
    Rejected { reason: &'a str },
    Fixed { sha: &'a str, note: Option<&'a str> },
}

/// Finds the finding `id`: the first comment of a review thread, or a
/// comment on the conversation.
async fn find<F: Forge>(ctx: &Ctx<'_, F>, id: u64) -> Result<Finding> {
    let threads = ctx.forge.review_threads(ctx.pr).await?;
    if let Some(thread) = threads
        .into_iter()
        .find(|t| t.comments.first().is_some_and(|c| c.id == id))
    {
        return Ok(Finding::Thread(thread));
    }
    let comments = ctx.forge.issue_comments(ctx.pr).await?;
    match comments.into_iter().find(|c| c.id == id) {
        Some(comment) => Ok(Finding::Comment(comment)),
        None => bail!(
            "{} has no review thread that starts with comment {id} and no comment {id}",
            ctx.pr
        ),
    }
}

fn not_recorded(store: &Store, pr: &PrRef, id: u64) -> Result<()> {
    if let Some(entry) = store::find(&store.load(pr)?, &id.to_string()) {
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
        .identify(&author)
        .map(|(name, _)| name.to_owned());
    let (source, path, line) = match finding {
        Finding::Thread(t) => (Source::Thread, t.path.clone(), t.line),
        Finding::Comment(_) => (Source::IssueComment, None, None),
    };
    let (kind, reason, fixed_sha) = match answer {
        Answer::Rejected { reason } => (Kind::Rejected, Some(reason.to_owned()), None),
        Answer::Fixed { sha, note } => (Kind::Fixed, note.map(str::to_owned), Some(sha.to_owned())),
    };
    Entry {
        v: VERSION,
        id: comment.id.to_string(),
        source,
        kind,
        bot,
        author,
        url: comment.url.clone(),
        path,
        line,
        commit: comment.commit.clone(),
        finding: comment.body.clone(),
        reason,
        fixed_sha,
        same_as: None,
        at: Timestamp::now(),
    }
}

/// Answers a finding on the pull request, resolves its thread and records it.
async fn answer<F: Forge>(ctx: &Ctx<'_, F>, id: u64, answer: Answer<'_>) -> Result<Entry> {
    not_recorded(ctx.store, ctx.pr, id)?;
    let finding = find(ctx, id).await?;
    let replies = &ctx.config.replies;
    let reply = match answer {
        Answer::Rejected { reason } => replies.rejected(reason),
        Answer::Fixed { sha, note } => replies.fixed(sha, note),
    };
    match &finding {
        Finding::Thread(thread) => {
            ctx.forge.reply_in_thread(ctx.pr, id, &reply).await?;
            // Always: the thread may have been reopened since it was read.
            ctx.forge.resolve_thread(&thread.id).await?;
        }
        Finding::Comment(comment) => {
            let body = replies.comment(&comment.url, &reply);
            ctx.forge.post_comment(ctx.pr, &body).await?;
        }
    }
    let entry = entry(ctx.config, &finding, answer);
    ctx.store.append(ctx.pr, &entry)?;
    Ok(entry)
}

/// Rejects the finding `id` with `reason`.
pub async fn reject<F: Forge>(ctx: &Ctx<'_, F>, id: u64, reason: &str) -> Result<Entry> {
    let reason = reason.trim();
    if reason.is_empty() {
        bail!("the reason is empty");
    }
    answer(ctx, id, Answer::Rejected { reason }).await
}

/// Marks the finding `id` as fixed in `sha`, by default the head of the pull
/// request.
pub async fn fixed<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: u64,
    sha: Option<&str>,
    note: Option<&str>,
) -> Result<Entry> {
    not_recorded(ctx.store, ctx.pr, id)?;
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    let sha = match sha {
        Some(sha) => sha.to_owned(),
        None => ctx.forge.head_sha(ctx.pr).await?,
    };
    answer(ctx, id, Answer::Fixed { sha: &sha, note }).await
}

/// Records findings that were rejected by hand, without writing to the pull
/// request. The reason of a thread is `reason` or the last reply of the
/// current user in it; a comment on the conversation needs `reason`.
/// Findings that are already recorded are left as they are.
pub async fn record<F: Forge>(
    ctx: &Ctx<'_, F>,
    ids: &[u64],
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
            (None, Finding::Comment(_)) => {
                bail!("comment {id} is not in a thread; give --reason")
            }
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
