//! Watches a pull request until it is ready to merge, closed or the time is
//! up: answers repeated findings, asks the bots for reviews and reports what
//! changed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use serde::Serialize;
use tokio::time::Instant;

use super::ready::{self, BotReady};
use super::request::{Asking, request_except};
use super::selection::{Selection, select};
use super::status::{OpenThread, Progress};
use super::{Checked, Ctx, check_new};
use crate::bots::{Bots, State};
use crate::config::EventsChoice;
use crate::forge::{Check, Forge, Listener};
use crate::matcher::LlmBackend;
use listen::listen;
use pace::{next_interval, outstanding, pause};

mod checks;
mod limit;
mod listen;
mod pace;

/// How many polls in a row may fail before `watch` gives up.
pub const MAX_ERRORS: u32 = 5;

/// How `watch` works.
#[derive(Debug)]
pub struct Options<'a> {
    /// What the pull request must come to.
    pub ready: ready::Options<'a>,
    /// The time between two polls.
    pub interval: Duration,
    /// The time between two polls while at most one check or review is
    /// outstanding and nothing waits for the agent. Capped by `interval`.
    pub settle_interval: Duration,
    /// When to stop waiting. Default: never.
    pub timeout: Option<Duration>,
    /// Whether to ask the bots for reviews of each head.
    pub request: bool,
    /// Only report what would happen; write nothing.
    pub dry_run: bool,
    /// Whether to look again as soon as the forge tells of a change.
    pub events: EventsChoice,
}

/// Something that changed on the pull request.
#[derive(Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The head of the pull request, at the start and when it changes.
    Head {
        sha: String,
    },
    /// A finding of a bot that repeats no rejected one.
    Finding(Checked),
    /// A finding that repeats a rejected one, answered like it.
    Repeat(Checked),
    /// A repeat that would be answered, without `dry_run`.
    WouldRepeat(Checked),
    /// A finding that a rule covers, answered with its reply.
    Rule(Checked),
    /// A finding a rule covers that would be answered, without `dry_run`.
    WouldRule(Checked),
    /// A bot was asked for a review.
    Requested {
        bot: String,
        detail: String,
    },
    /// A bot would be asked, without `dry_run`.
    WouldRequest {
        bot: String,
        detail: String,
    },
    /// A label was added that switches a bot on or off, so the gate waits
    /// for the bots of the personal list.
    Labeled {
        label: String,
    },
    /// A label would be added, without `dry_run`.
    WouldLabel {
        label: String,
    },
    /// Where a required bot stands, when it changes.
    Bot(BotReady),
    /// A review thread that a person opened.
    Thread(OpenThread),
    /// A check, when its state changes.
    Check(Check),
    /// The language model failed, or something about the bots chosen for
    /// the pull request.
    Warning {
        message: String,
    },
    /// A poll failed; `watch` tries again.
    Error {
        message: String,
    },
    /// GitHub's rate limit is used up; `watch` goes on at `until`.
    Limited {
        until: Timestamp,
        message: String,
    },
    /// A required bot would not review the head, and nothing waives it.
    Declined {
        bot: String,
        url: Option<String>,
    },
    /// The pull request came to conflict with its base branch.
    Conflict,
    /// The base branch moved on, and wants the pull request to be up to
    /// date before a merge. `updating`: the repository brings it up to
    /// date by itself.
    Behind {
        updating: bool,
    },
    Ready,
    Closed,
    Timeout,
}

/// Why `watch` stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Ready,
    /// A required bot declined the head: waiting would not help.
    Declined,
    Closed,
    Timeout,
    /// [`resume`] reported something and returned; nothing is over.
    Paused,
}

/// What was reported of a bot: ready, waived, progress, passes, the commit
/// of its result, its reviews of the pull request and their limit.
type SeenBot = (
    bool,
    bool,
    Progress,
    u32,
    Option<String>,
    Option<u32>,
    Option<u32>,
);

/// What a watch reported so far, so [`resume`] reports only what changed
/// since.
#[derive(Debug, Default)]
pub struct Seen {
    /// Whether to return after the first poll that reported something.
    pause: bool,
    head: Option<String>,
    /// The polls in a row that failed.
    errors: u32,
    /// When the rate limit that holds up the polls resets; it was reported.
    limited: Option<Timestamp>,
    /// The findings checked for good.
    findings: BTreeSet<String>,
    /// The findings reported.
    reported: BTreeSet<String>,
    /// The bots asked for a review of the head, with how many reviews of
    /// the head they had then come to a result, and when.
    requested: BTreeMap<String, (u32, Instant)>,
    bots: BTreeMap<String, SeenBot>,
    threads: BTreeSet<u64>,
    /// Whether the pull request conflicts with its base.
    conflict: bool,
    /// Whether it must be brought up to date with its base.
    behind: bool,
    /// The checks that did not pass, by name and link: several can have
    /// the same name.
    checks: BTreeMap<(String, Option<String>), Check>,
    /// How many of `checks` were run again and have no new run yet.
    awaited: usize,
    /// The polls in a row that held back `READY` for them.
    held: u32,
    /// The warnings about the bots, each reported once.
    warned: BTreeSet<String>,
    /// The labels reported as they would be added.
    would_label: BTreeSet<String>,
    /// What the last poll found outstanding, see [`outstanding`].
    outstanding: Option<usize>,
    /// What wakes the watch up before the next poll, from the first poll
    /// on.
    listener: Option<Listener>,
}

/// Polls the pull request until it is ready, closed or `options.timeout` is
/// up, and hands every change to `emit`. Gives up when [`MAX_ERRORS`] polls
/// in a row fail; at a rate limit, it waits for the reset instead.
pub async fn watch<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    options: &Options<'_>,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<End> {
    run(ctx, llm, options, &mut Seen::default(), emit).await
}

/// Like [`watch`], but goes on from `seen` and returns [`End::Paused`] after
/// the first poll that reported something. Calls in a row with the same
/// `seen` report each change once.
pub async fn resume<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    options: &Options<'_>,
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<End> {
    seen.pause = true;
    run(ctx, llm, options, seen, emit).await
}

async fn run<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    options: &Options<'_>,
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<End> {
    ready::known(&ctx.config.bots, options.ready.names())?;
    let deadline = options.timeout.map(|t| Instant::now() + t);
    let reported = AtomicBool::new(false);
    let mut emit = |event: &Event| {
        // A failed poll is tried again: it is no change to report.
        let failed = matches!(event, Event::Error { .. } | Event::Limited { .. });
        reported.fetch_or(!failed, Ordering::Relaxed);
        emit(event)
    };
    // The limit may also be one that an earlier call with this `seen` hit.
    while limit::over(seen.limited, deadline).await {
        match poll(ctx, llm, options, seen, &mut emit).await {
            Ok(Some(end)) => return Ok(end),
            Ok(None) => {
                seen.errors = 0;
                seen.limited = None;
            }
            Err(err) if let Some((resets, limited)) = limit::limited(&err) => {
                seen.outstanding = None;
                if seen.limited.replace(resets).is_none() {
                    emit(&limited)?;
                }
            }
            Err(err) => {
                seen.errors += 1;
                // Retry at the regular interval, so a short outage near the
                // end doesn't use up the retries within a minute.
                seen.outstanding = None;
                emit(&Event::Error {
                    message: format!("{err:#}"),
                })?;
                if seen.errors >= MAX_ERRORS {
                    let errors = seen.errors;
                    return Err(err.context(format!("{errors} polls in a row failed")));
                }
            }
        }
        listen(ctx, options, seen, &mut emit)?;
        if seen.pause && reported.load(Ordering::Relaxed) {
            return Ok(End::Paused);
        }
        // After a failed poll, an event does not cut the wait short.
        let wake = seen.listener.as_ref().filter(|_| seen.errors == 0);
        let wake = wake.map(Listener::wake);
        if !pause(next_interval(options, seen.outstanding), deadline, wake).await {
            break;
        }
    }
    emit(&Event::Timeout)?;
    Ok(End::Timeout)
}

/// Looks at the pull request once; returns why to stop, if there is a reason.
async fn poll<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    options: &Options<'_>,
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<Option<End>> {
    let pull = ctx.forge.pull(ctx.pr).await?;
    if !pull.open {
        emit(&Event::Closed)?;
        return Ok(Some(End::Closed));
    }
    if seen.head.as_deref() != Some(pull.head.as_str()) {
        emit(&Event::Head {
            sha: pull.head.clone(),
        })?;
        seen.head = Some(pull.head.clone());
        seen.requested.clear();
        // The checks of the old head say nothing about the new one.
        seen.checks.clear();
    }
    let selection = select(ctx, options.ready.bots, &pull).await?;
    labels(ctx, &selection, options.dry_run, seen, emit).await?;
    findings(ctx, llm, options.dry_run, seen, emit).await?;
    // A waived pull request waits for no bot, so none is asked.
    if options.request && selection.waiver.is_none() {
        requests(ctx, options, &selection, seen, emit).await?;
    }
    let readiness = ready::ready(
        ctx,
        &ready::Options {
            selection: Some(&selection),
            ..options.ready
        },
    )
    .await?;
    let bots = Bots::new(&ctx.config.bots);
    seen.outstanding = outstanding(&readiness, |name| {
        bots.claimer(name).map(|(bot, _)| bot.to_owned())
    });
    warn(&readiness.warnings, seen, emit)?;
    let declined: Vec<Event> = readiness
        .bots
        .iter()
        .filter(|b| !b.ready && b.state == Progress::Done(State::Declined))
        .map(|b| Event::Declined {
            bot: b.bot.clone(),
            url: b.url.clone(),
        })
        .collect();
    for bot in readiness.bots {
        // A result that counts from another earlier commit is a change too.
        let now = (
            bot.ready,
            bot.waived,
            bot.state,
            bot.passes,
            bot.commit.clone(),
            bot.reviews,
            bot.max_reviews,
        );
        if seen.bots.insert(bot.bot.clone(), now.clone()) != Some(now) {
            emit(&Event::Bot(bot))?;
        }
    }
    // A thread resolved and opened again is reported again.
    let open: BTreeSet<u64> = readiness.open_threads.iter().map(|t| t.id).collect();
    seen.threads.retain(|id| open.contains(id));
    for thread in readiness.open_threads {
        // The threads of bots are findings.
        if thread.bot.is_none() && seen.threads.insert(thread.id) {
            emit(&Event::Thread(thread))?;
        }
    }
    checks::report(readiness.checks, &readiness.passed, seen, emit)?;
    // Reported once each time it comes to conflict.
    if readiness.conflict && !seen.conflict {
        emit(&Event::Conflict)?;
    }
    seen.conflict = readiness.conflict;
    if readiness.behind && !seen.behind {
        emit(&Event::Behind {
            updating: readiness.updating,
        })?;
    }
    seen.behind = readiness.behind;
    if !declined.is_empty() {
        for event in &declined {
            emit(event)?;
        }
        return Ok(Some(End::Declined));
    }
    if !checks::hold(readiness.ready, seen) && readiness.ready {
        emit(&Event::Ready)?;
        return Ok(Some(End::Ready));
    }
    Ok(None)
}

/// Checks the findings not seen yet.
async fn findings<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    dry_run: bool,
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<()> {
    let report = check_new(ctx, llm, &seen.findings, dry_run).await?;
    let failed = report.warning.is_some();
    if let Some(message) = report.warning {
        emit(&Event::Warning { message })?;
    }
    for checked in report.checked {
        // Without the model, a new finding is checked again next time.
        if !failed || checked.answered() {
            seen.findings.insert(checked.id.clone());
        }
        // A finding the model recognizes later is reported again as a
        // repeat.
        if !seen.reported.insert(checked.id.clone()) && !checked.answered() {
            continue;
        }
        let event = match (checked.rule.is_some(), checked.same_as.is_some(), dry_run) {
            (true, _, false) => Event::Rule(checked),
            (true, _, true) => Event::WouldRule(checked),
            (false, true, false) => Event::Repeat(checked),
            (false, true, true) => Event::WouldRepeat(checked),
            (false, false, _) => Event::Finding(checked),
        };
        emit(&event)?;
    }
    Ok(())
}

/// Adds the labels that show the personal list on the pull request, and
/// reports each warning about the bots chosen once.
async fn labels<F: Forge>(
    ctx: &Ctx<'_, F>,
    selection: &Selection,
    dry_run: bool,
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<()> {
    let (labeled, warnings) = selection.apply(ctx, dry_run).await;
    let mut events: Vec<Event> = labeled
        .into_iter()
        .map(|label| Event::Labeled { label })
        .collect();
    if dry_run {
        // A dry run adds nothing, so the same label comes again.
        let new = selection
            .add
            .iter()
            .filter(|label| seen.would_label.insert((*label).clone()));
        events.extend(new.map(|label| Event::WouldLabel {
            label: label.clone(),
        }));
    }
    events.iter().try_for_each(&mut *emit)?;
    warn(&warnings, seen, emit)
}

/// Reports each of `warnings` that was not reported yet.
fn warn(
    warnings: &[String],
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<()> {
    warnings
        .iter()
        .filter(|message| seen.warned.insert((*message).clone()))
        .try_for_each(|message| {
            emit(&Event::Warning {
                message: message.clone(),
            })
        })
}

/// Asks the bots that were not asked for the head yet.
async fn requests<F: Forge>(
    ctx: &Ctx<'_, F>,
    options: &Options<'_>,
    selection: &Selection,
    seen: &mut Seen,
    emit: &mut (dyn FnMut(&Event) -> Result<()> + Send),
) -> Result<()> {
    // A bot is asked again with the retry, if it does not answer.
    let retry = ctx.config.request.retry_secs;
    let except: BTreeMap<String, u32> = seen
        .requested
        .iter()
        .filter(|(_, (_, at))| retry == 0 || at.elapsed() < Duration::from_secs(retry))
        .map(|(bot, (passes, _))| (bot.clone(), *passes))
        .collect();
    let asked = request_except(
        (ctx, ctx.forge),
        (
            options.ready.bots,
            options.ready.clean_streak,
            options.ready.max_reviews,
        ),
        selection,
        &except,
        options.dry_run,
    )
    .await?;
    for asked in asked {
        let (bot, detail) = (asked.bot.clone(), asked.detail);
        let event = match asked.result {
            Asking::Skipped => continue,
            Asking::Requested => Event::Requested { bot, detail },
            Asking::WouldRequest => Event::WouldRequest { bot, detail },
        };
        // Asked once for each head and pass, and again after the retry.
        seen.requested
            .insert(asked.bot, (asked.passes, Instant::now()));
        emit(&event)?;
    }
    Ok(())
}
