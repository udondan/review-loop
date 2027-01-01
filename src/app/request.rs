//! Asks the bots for a review of the head of a pull request.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;

use super::Ctx;
use super::ready::PerBot;
use super::selection::{Selection, select};
use super::status::{BotStatus, Progress, Snapshot, Status, summarize};
use crate::bots::{BotSpec, Request, State, strip_bot_suffix};
use crate::forge::{Comment, Forge};
use crate::pr_ref::PrRef;

/// What `request` did for a bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Asked {
    pub bot: String,
    pub result: Asking,
    /// How the bot was asked, or why it was not.
    pub detail: String,
    /// How many reviews of the head it had come to a result.
    #[serde(skip)]
    pub passes: u32,
}

/// What `request` did.
#[derive(Debug)]
pub struct Requests {
    /// What it did for each bot, by name.
    pub asked: Vec<Asked>,
    /// What could not be read, so a bot may be asked again.
    pub warning: Option<String>,
    /// The labels added so the pull request shows the personal list.
    pub labeled: Vec<String>,
    /// Labels that switch nothing or could not be added, and bots switched
    /// off that the pull request would wait for otherwise.
    pub warnings: Vec<String>,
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

/// Asks `bots`, by default the bots chosen for the pull request (see
/// [`super::selection`]) or else every bot that took part or is required,
/// for a review of the head. A bot switched off for the pull request is
/// never asked. A bot is skipped if it reviews by itself, has as many
/// results for the head as its clean streak needs, was asked since the head
/// was committed or since its latest result, or shows since then that it
/// reviews the head; with a comment, it is asked again after
/// `request.retry_secs`. A bot with as many reviews of the pull request as
/// its `max_reviews`, from `limits` or else its configuration, is skipped.
/// With `again`, a bot asked by comment or as a reviewer is asked even if it
/// was asked or shows a review under way. Where the personal list differs
/// from the repository's, the labels that make up for it are added first.
/// With `dry_run`, nothing is written.
pub async fn request<F: Forge>(
    ctx: &Ctx<'_, F>,
    (bots, limits): (&[String], &PerBot),
    (again, dry_run): (bool, bool),
) -> Result<Requests> {
    super::ready::known(&ctx.config.bots, bots)?;
    super::ready::known(&ctx.config.bots, limits.iter().map(|(bot, _)| bot))?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(&ctx.config.bots, &snapshot);
    let selection = select(ctx, bots, &snapshot.pull).await?;
    let (labeled, warnings) = selection.apply(ctx, dry_run).await;
    Ok(Requests {
        asked: ask(
            (ctx, ctx.forge),
            (&snapshot, &status, &selection),
            (&[], limits),
            &BTreeMap::new(),
            (again, dry_run),
        )
        .await?,
        warning: status.warning,
        labeled,
        warnings,
    })
}

/// Like `request`, with the clean streaks in `streaks` and the limits in
/// `limits` before those of the configuration, but leaves out a bot in `except` while it has as many
/// passes as given there, and asks none if the token may not read the checks.
/// `selection` is the bots chosen, if already read. What is read comes from
/// the forge of `ctx`; the bots are asked through `by`.
pub async fn request_except<F: Forge>(
    (ctx, by): (&Ctx<'_, F>, &F),
    (bots, streaks, limits): (&[String], &PerBot, &PerBot),
    selection: &Selection,
    except: &BTreeMap<String, u32>,
    dry_run: bool,
) -> Result<Vec<Asked>> {
    super::ready::known(&ctx.config.bots, bots)?;
    let snapshot = Snapshot::read(ctx).await?;
    let status = summarize(&ctx.config.bots, &snapshot);
    if let Err(err) = snapshot.checks {
        return Err(err.into());
    }
    ask(
        (ctx, by),
        (&snapshot, &status, selection),
        (streaks, limits),
        except,
        (false, dry_run),
    )
    .await
}

/// Asks `bots` for a review through `by`, as the pull request stands.
async fn ask<F: Forge>(
    (ctx, by): (&Ctx<'_, F>, &F),
    (snapshot, status, selection): (&Snapshot, &Status, &Selection),
    (streaks, limits): (&PerBot, &PerBot),
    except: &BTreeMap<String, u32>,
    (again, dry_run): (bool, bool),
) -> Result<Vec<Asked>> {
    let specs = &ctx.config.bots;
    let now = Timestamp::now();
    let since = since(snapshot.since, ctx.config.request.retry_secs, now);
    let names = names(ctx, selection, status);
    let at_limit = at_limit(ctx, snapshot, &names, limits).await?;
    let mut asked = Vec::new();
    for name in names.iter().map(String::as_str) {
        let spec = &specs[name];
        let bot = status.bots.iter().find(|b| b.bot == name);
        let passes = bot.map_or(0, |b| b.passes);
        if except.get(name) == Some(&passes) {
            continue;
        }
        // The last override counts, as in `ready`.
        let needed = streaks
            .iter()
            .rfind(|(bot, _)| bot == name)
            .map_or(spec.ready.clean_streak, |(_, n)| *n)
            .max(1);
        let since = if again { now } else { since };
        let planned = if at_limit.contains(name) {
            Err("max_reviews")
        } else {
            plan(spec, bot, needed, snapshot, (since, again))
        };
        let (result, detail) = match planned {
            Err(reason) => (Asking::Skipped, reason.to_owned()),
            Ok((ask, _)) if dry_run => (Asking::WouldRequest, ask.describe()),
            Ok((ask, since)) => {
                if ask.send(by, ctx.pr, since).await? {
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
            passes,
        });
    }
    Ok(asked)
}

/// The bots to ask: the chosen ones, else those that took part and those
/// `ready` waits for in any case; each once, and none switched off.
fn names<F>(ctx: &Ctx<'_, F>, selection: &Selection, status: &Status) -> Vec<String> {
    let mut names = selection.chosen(|| {
        let required = ctx
            .config
            .bots
            .iter()
            .filter(|(_, spec)| spec.enabled && spec.ready.required == Some(true))
            .map(|(name, _)| name.clone());
        status
            .bots
            .iter()
            .map(|b| b.bot.clone())
            .chain(required)
            .collect()
    });
    names.retain(|name| !selection.is_off(name));
    names
}

/// The bots of `names` with as many reviews of the pull request as their
/// `max_reviews`, from `limits` or else their configuration.
async fn at_limit<'a, F: Forge>(
    ctx: &Ctx<'_, F>,
    snapshot: &Snapshot,
    names: &'a [String],
    limits: &PerBot,
) -> Result<BTreeSet<&'a str>> {
    let specs = &ctx.config.bots;
    let limited: BTreeMap<&str, u32> = names
        .iter()
        .filter_map(|name| {
            Some((
                name.as_str(),
                super::ready::max_reviews(&specs[name], limits, name)?,
            ))
        })
        .collect();
    if limited.is_empty() {
        return Ok(BTreeSet::new());
    }
    let reviews = super::ready::reviews(ctx, snapshot, &limited).await?;
    Ok(limited
        .into_iter()
        .filter(|(name, max)| reviews.get(*name).copied().unwrap_or(0) >= *max)
        .map(|(name, _)| name)
        .collect())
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

    /// Whether the bot was asked like this at or after `since`, or still is.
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
    async fn send<F: Forge>(self, forge: &F, pr: &PrRef, since: Timestamp) -> Result<bool> {
        match self {
            Self::Comment(comment) => {
                let id = forge.post_comment(pr, comment).await?;
                // Of the runs that ask at the same time, the first comment
                // stays. Only a list with the new comment shows the earlier
                // ones for sure.
                let first = forge
                    .issue_comments_with(pr, id)
                    .await?
                    .iter()
                    .filter(|c| asks(c, comment, since))
                    .map(|c| c.id)
                    .min();
                if first.is_some_and(|first| first < id) {
                    forge.delete_comment(pr, id).await?;
                    return Ok(false);
                }
            }
            Self::Reviewer(reviewer) => forge.request_reviewer(pr, reviewer).await?,
            Self::Label(label) => forge.add_label(pr, label).await?,
        }
        Ok(true)
    }
}

/// Whether `c` asks a bot with `comment` for a review, at or after `since`.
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

/// How to ask a bot, and since when a request counts, or why it is not asked.
/// A request counts from `since` on. A bot that needs `needed` results of
/// the head and has fewer is asked again, unless it was asked since its
/// latest result. With `again`, a bot still listed as a reviewer is asked
/// again.
fn plan<'a>(
    spec: &'a BotSpec,
    bot: Option<&BotStatus>,
    needed: u32,
    snapshot: &Snapshot,
    (since, again): (Timestamp, bool),
) -> Result<(Ask<'a>, Timestamp), &'static str> {
    let ask = match &spec.request {
        Request::Auto => return Err("reviews by itself"),
        Request::Off => return Err("off"),
        Request::Comment { comment } => Ask::Comment(comment),
        Request::Reviewer { reviewer } => Ask::Reviewer(reviewer),
        Request::Label { label } => Ask::Label(label),
    };
    let progress = bot.map_or(Progress::Waiting, |b| b.state);
    let passed = matches!(progress, Progress::Done(State::Clean | State::Findings));
    let since = match bot {
        Some(bot) if passed && bot.passes < needed => bot.at.map_or(since, |at| at.max(since)),
        _ if passed => return Err("done"),
        _ => since,
    };
    if progress == Progress::Done(State::Declined) {
        // Asking again would not change its answer.
        Err("declined")
    } else if progress == Progress::Reviewing
        && bot.and_then(|b| b.at).is_some_and(|at| at >= since)
    {
        // A review that shows no sign of life since `since` may be stuck.
        Err("reviewing")
    } else if !(again && matches!(ask, Ask::Reviewer(_))) && ask.done(spec, snapshot, since) {
        Err("requested")
    } else {
        Ok((ask, since))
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
