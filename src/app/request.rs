//! Asks the bots for a review of the head of a pull request.

use std::collections::BTreeSet;

use anyhow::Result;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;

use super::Ctx;
use super::status::{Progress, Snapshot, Status, summarize};
use crate::bots::{BotSpec, Request, State, strip_bot_suffix};
use crate::forge::{Comment, Forge};

/// What `request` did for a bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Asked {
    pub bot: String,
    pub result: Asking,
    /// How the bot was asked, or why it was not.
    pub detail: String,
}

/// What `request` did.
#[derive(Debug)]
pub struct Requests {
    /// What it did for each bot, by name.
    pub asked: Vec<Asked>,
    /// What could not be read, so a bot may be asked again.
    pub warning: Option<String>,
}

/// Whether a bot was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Asking {
    Requested,
    /// It would have been asked, without `dry_run`.
    WouldRequest,
    Skipped,
}

impl Asking {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "REQUESTED",
            Self::WouldRequest => "WOULD_REQUEST",
            Self::Skipped => "SKIPPED",
        }
    }
}

/// Asks `bots`, by default the active bots (see [`crate::config::active`])
/// or else every bot that took part or is required, for a review of the
/// head. A bot is skipped if it reviews by itself, has a result for the head
/// or was asked since the head was committed; with a comment, it is asked
/// again after `request.retry_secs`. With `dry_run`, nothing is written.
pub async fn request<F: Forge>(
    ctx: &Ctx<'_, F>,
    bots: &[String],
    dry_run: bool,
) -> Result<Requests> {
    super::ready::known(&ctx.config.bots, bots)?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(&ctx.config.bots, &snapshot);
    Ok(Requests {
        asked: ask(ctx, (&snapshot, &status), bots, &BTreeSet::new(), dry_run).await?,
        warning: status.warning,
    })
}

/// Like `request`, but leaves out the bots in `except`, and asks none if the
/// token may not read the checks.
pub async fn request_except<F: Forge>(
    ctx: &Ctx<'_, F>,
    bots: &[String],
    except: &BTreeSet<String>,
    dry_run: bool,
) -> Result<Vec<Asked>> {
    super::ready::known(&ctx.config.bots, bots)?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(&ctx.config.bots, &snapshot);
    if let Err(err) = snapshot.checks {
        return Err(err.into());
    }
    ask(ctx, (&snapshot, &status), bots, except, dry_run).await
}

/// Asks `bots` for a review, as the pull request stands.
async fn ask<F: Forge>(
    ctx: &Ctx<'_, F>,
    (snapshot, status): (&Snapshot, &Status),
    bots: &[String],
    except: &BTreeSet<String>,
    dry_run: bool,
) -> Result<Vec<Asked>> {
    let specs = &ctx.config.bots;
    let since = since(
        snapshot.since,
        ctx.config.request.retry_secs,
        Timestamp::now(),
    );
    let chosen = super::ready::chosen(ctx, bots)?;
    let mut names: Vec<&str> = if let Some(chosen) = &chosen {
        chosen.iter().map(String::as_str).collect()
    } else {
        // The bots that took part, and those `ready` waits for in any case.
        let required = specs
            .iter()
            .filter(|(_, spec)| spec.enabled && spec.ready.required == Some(true))
            .map(|(name, _)| name.as_str());
        let mut names: Vec<&str> = status.bots.iter().map(|b| b.bot.as_str()).collect();
        names.extend(required);
        names.sort_unstable();
        names
    };
    // A bot named twice is asked once.
    let mut seen = BTreeSet::new();
    names.retain(|name| !except.contains(*name) && seen.insert(*name));
    let mut asked = Vec::new();
    for name in names {
        let spec = &specs[name];
        let progress = status
            .bots
            .iter()
            .find(|b| b.bot == name)
            .map_or(Progress::Waiting, |b| b.state);
        let (result, detail) = match plan(spec, progress, snapshot, since) {
            Err(reason) => (Asking::Skipped, reason.to_owned()),
            Ok(ask) if dry_run => (Asking::WouldRequest, ask.describe()),
            Ok(ask) => {
                if ask.send(ctx, since).await? {
                    (Asking::Requested, ask.describe())
                } else {
                    (Asking::Skipped, "requested".to_owned())
                }
            }
        };
        asked.push(Asked {
            bot: name.to_owned(),
            result,
            detail,
        });
    }
    Ok(asked)
}

/// How a bot is asked for a review.
#[derive(Debug, Clone, Copy)]
enum Ask<'a> {
    Comment(&'a str),
    Reviewer(&'a str),
    Label(&'a str),
}

impl Ask<'_> {
    fn describe(self) -> String {
        match self {
            Self::Comment(comment) => format!("comment {comment}"),
            Self::Reviewer(reviewer) => format!("reviewer {reviewer}"),
            Self::Label(label) => format!("label {label}"),
        }
    }

    /// Whether the bot was asked like this since the head was committed, by
    /// a comment written at `since` or later.
    fn done(self, spec: &BotSpec, snapshot: &Snapshot, since: Timestamp) -> bool {
        match self {
            Self::Comment(comment) => snapshot.comments.iter().any(|c| asks(c, comment, since)),
            Self::Reviewer(reviewer) => snapshot.pull.reviewers.iter().any(|r| {
                strip_bot_suffix(r).eq_ignore_ascii_case(strip_bot_suffix(reviewer))
                        // It may be listed with another of its logins.
                        || spec.has_login(reviewer) && spec.has_login(r)
            }),
            Self::Label(label) => snapshot
                .pull
                .labels
                .iter()
                .any(|l| l.eq_ignore_ascii_case(label)),
        }
    }

    /// Asks the bot; `false` if another run asked it at the same time and
    /// came first.
    async fn send<F: Forge>(self, ctx: &Ctx<'_, F>, since: Timestamp) -> Result<bool> {
        match self {
            Self::Comment(comment) => {
                let id = ctx.forge.post_comment(ctx.pr, comment).await?;
                // Of the runs that ask at the same time, the first comment stays.
                let first = ctx
                    .forge
                    .issue_comments(ctx.pr)
                    .await?
                    .iter()
                    .filter(|c| asks(c, comment, since))
                    .map(|c| c.id)
                    .min();
                if first.is_some_and(|first| first < id) {
                    ctx.forge.delete_comment(ctx.pr, id).await?;
                    return Ok(false);
                }
            }
            Self::Reviewer(reviewer) => ctx.forge.request_reviewer(ctx.pr, reviewer).await?,
            Self::Label(label) => ctx.forge.add_label(ctx.pr, label).await?,
        }
        Ok(true)
    }
}

/// Whether `c` asks a bot with `comment` for a review, at `since` or later.
fn asks(c: &Comment, comment: &str, since: Timestamp) -> bool {
    c.created_at >= since && c.body.trim().eq_ignore_ascii_case(comment.trim())
}

/// Since when a comment asks a bot for a review of the head committed at
/// `head`: an older one is `retry_secs` old at `now`, so the bot is asked
/// again. 0: no comment gets that old.
pub fn since(head: Timestamp, retry_secs: u64, now: Timestamp) -> Timestamp {
    let retry = SignedDuration::from_secs(i64::try_from(retry_secs).unwrap_or(i64::MAX));
    match now.checked_sub(retry) {
        Ok(retried) if retry_secs > 0 => head.max(retried),
        _ => head,
    }
}

/// How to ask a bot, or why it is not asked.
fn plan<'a>(
    spec: &'a BotSpec,
    progress: Progress,
    snapshot: &Snapshot,
    since: Timestamp,
) -> Result<Ask<'a>, &'static str> {
    let ask = match &spec.request {
        Request::Auto => return Err("reviews by itself"),
        Request::Off => return Err("off"),
        Request::Comment { comment } => Ask::Comment(comment),
        Request::Reviewer { reviewer } => Ask::Reviewer(reviewer),
        Request::Label { label } => Ask::Label(label),
    };
    if matches!(progress, Progress::Done(State::Clean | State::Findings)) {
        Err("done")
    } else if progress == Progress::Done(State::Declined) {
        // Asking again would not change its answer.
        Err("declined")
    } else if ask.done(spec, snapshot, since) {
        Err("requested")
    } else {
        Ok(ask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_after_the_wait() {
        let head: Timestamp = "2026-12-11T12:00:00Z".parse().unwrap();
        let now: Timestamp = "2026-12-11T14:00:00Z".parse().unwrap();
        let hour: Timestamp = "2026-12-11T13:00:00Z".parse().unwrap();
        assert_eq!(since(head, 3600, now), hour);
        // Asked again only for the head.
        assert_eq!(since(head, 3 * 3600, now), head);
        assert_eq!(since(head, 0, now), head);
        assert_eq!(since(head, u64::MAX, now), head);
    }
}
