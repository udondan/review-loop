//! Where the review of a pull request stands: what each bot came to for its
//! head, and which threads are open.

use std::collections::BTreeMap;

use anyhow::Result;
use jiff::Timestamp;
use serde::{Serialize, Serializer};

use super::Ctx;
use crate::bots::{BotSpec, Bots, ReportedIn, State};
use crate::forge::{Check, Comment, Forbidden, Forge, Pull, Thread};

/// Where the review of a pull request stands.
#[derive(Debug, Serialize)]
pub struct Status {
    /// The commit at the head of the pull request.
    pub head: String,
    /// Every bot that took part, by name.
    pub bots: Vec<BotStatus>,
    pub open_threads: Vec<OpenThread>,
    /// What could not be read, so results may be missing.
    #[serde(skip)]
    pub warning: Option<String>,
}

/// What a bot came to for the head of the pull request.
#[derive(Debug, Serialize)]
pub struct BotStatus {
    pub bot: String,
    pub state: Progress,
    /// The comment, review or check that reports it.
    pub url: Option<String>,
    /// How many reviews of the head came to `clean` or `findings`.
    pub passes: u32,
}

/// How far the review of a bot is for the head of the pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// No result for the head yet.
    Waiting,
    /// Its adapter does not say how its results look.
    Unknown,
    /// The latest result for the head.
    Done(State),
}

impl Progress {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Unknown => "unknown",
            Self::Done(state) => state.as_str(),
        }
    }
}

impl Serialize for Progress {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// A review thread that is not resolved.
#[derive(Debug, Serialize)]
pub struct OpenThread {
    /// The ID of its first comment.
    pub id: u64,
    /// The bot that opened it, if a bot did.
    pub bot: Option<String>,
    pub author: Option<String>,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub url: String,
}

/// A bot, its latest result for the head, if it has one, and how many of
/// its reviews of the head came to a result.
struct Track<'a> {
    spec: &'a BotSpec,
    latest: Option<Reported<'a>>,
    /// The latest result that only counts without a pass.
    fallback: Option<Reported<'a>>,
    passes: u32,
}

/// A result, and when it was reported.
#[derive(Clone, Copy)]
struct Reported<'a> {
    comment: &'a Comment,
    state: State,
    at: Timestamp,
}

/// Whether a result comes to something, unlike a quota or an error.
fn is_pass(state: State) -> bool {
    matches!(state, State::Clean | State::Findings)
}

/// Puts `new` into `slot`, unless the result there is later.
fn keep_latest<'a>(slot: &mut Option<Reported<'a>>, new: Reported<'a>) {
    if slot.is_none_or(|old| new.at >= old.at) {
        *slot = Some(new);
    }
}

impl Track<'_> {
    /// Lets the fallback count if no review of the head came to a result.
    fn settle(&mut self) {
        if let Some(fallback) = self.fallback.take()
            && self.passes == 0
        {
            self.passes = u32::from(is_pass(fallback.state));
            keep_latest(&mut self.latest, fallback);
        }
    }
}

/// The bots that took part, each with its latest result for the head.
struct Seen<'a> {
    bots: Bots<'a>,
    head: &'a str,
    /// When the head was committed: a result that names no commit counts for
    /// the head if it came later.
    since: Timestamp,
    tracks: BTreeMap<&'a str, Track<'a>>,
}

impl<'a> Seen<'a> {
    /// The bot that wrote `comment`, with its name.
    fn bot(&self, comment: &Comment) -> Option<(&'a str, &'a BotSpec)> {
        self.bots.author(comment)
    }

    /// The track of a bot that took part.
    fn track(&mut self, name: &'a str, spec: &'a BotSpec) -> &mut Track<'a> {
        self.tracks.entry(name).or_insert(Track {
            spec,
            latest: None,
            fallback: None,
            passes: 0,
        })
    }

    /// Notes that the author of `comment` took part, if the comment shows it.
    fn note(&mut self, comment: &Comment) {
        if let Some((name, spec)) = self.bot(comment)
            && spec.takes_part(&comment.body)
        {
            self.track(name, spec);
        }
    }

    /// Reads the result `comment` reports, if it reports one.
    fn read(&mut self, place: ReportedIn, comment: &'a Comment) {
        let Some((name, spec)) = self.bot(comment) else {
            return;
        };
        let Some(verdict) = spec.verdict(place, &comment.body) else {
            return;
        };
        let (head, since) = (self.head, self.since);
        let track = self.track(name, spec);
        let current = match verdict.commit.as_deref().or(comment.commit.as_deref()) {
            Some(commit) => head.starts_with(commit),
            None => comment.created_at >= since,
        };
        if !current {
            return;
        }
        let new = Reported {
            comment,
            state: verdict.state,
            // A comment that names its commit is edited for each review.
            at: if verdict.commit.is_some() {
                comment.updated_at
            } else {
                comment.created_at
            },
        };
        if verdict.fallback {
            keep_latest(&mut track.fallback, new);
            return;
        }
        track.passes += u32::from(is_pass(new.state));
        keep_latest(&mut track.latest, new);
    }
}

/// What a pull request holds, read at one time.
#[derive(Debug)]
pub struct Snapshot {
    pub pull: Pull,
    /// When the head was committed.
    pub since: Timestamp,
    pub threads: Vec<Thread>,
    pub comments: Vec<Comment>,
    pub reviews: Vec<Comment>,
    /// The checks of the head, or why the token may not read them.
    pub checks: Result<Vec<Check>, Forbidden>,
}

impl Snapshot {
    /// Reads the pull request.
    pub async fn read<F: Forge>(ctx: &Ctx<'_, F>) -> Result<Self> {
        let pull = ctx.forge.pull(ctx.pr).await?;
        let editors = ctx.forge.editors(ctx.pr).await?;
        Ok(Self {
            since: ctx.forge.commit_time(ctx.pr, &pull.head).await?,
            threads: ctx.forge.review_threads(ctx.pr).await?,
            comments: edited(ctx.forge.issue_comments(ctx.pr).await?, &editors.comments),
            reviews: edited(ctx.forge.reviews(ctx.pr).await?, &editors.reviews),
            checks: match ctx.forge.checks(ctx.pr, &pull.head).await {
                Ok(checks) => Ok(checks),
                Err(err) => Err(err.downcast::<Forbidden>()?),
            },
            pull,
        })
    }
}

/// Marks the comments in `edited` as changed by someone other than their
/// author.
fn edited(mut comments: Vec<Comment>, edited: &[u64]) -> Vec<Comment> {
    for comment in &mut comments {
        comment.edited_by_other |= edited.contains(&comment.id);
    }
    comments
}

/// Where the review of the pull request stands.
pub async fn status<F: Forge>(ctx: &Ctx<'_, F>) -> Result<Status> {
    Ok(summarize(&ctx.config.bots, &Snapshot::read(ctx).await?))
}

/// Where the review stands in `snapshot`, with the bots of `specs`.
pub fn summarize(specs: &BTreeMap<String, BotSpec>, snapshot: &Snapshot) -> Status {
    let mut seen = Seen {
        bots: Bots::new(specs),
        head: &snapshot.pull.head,
        since: snapshot.since,
        tracks: BTreeMap::new(),
    };
    let mut open_threads = Vec::new();
    for thread in &snapshot.threads {
        for comment in &thread.comments {
            seen.note(comment);
        }
        let Some(first) = thread.comments.first() else {
            continue;
        };
        if !thread.resolved {
            open_threads.push(OpenThread {
                id: first.id,
                bot: seen.bots.author(first).map(|(name, _)| name.to_owned()),
                author: first.author.clone(),
                path: thread.path.clone(),
                line: thread.line,
                url: first.url.clone(),
            });
        }
    }
    for comment in &snapshot.comments {
        seen.note(comment);
        seen.read(ReportedIn::IssueComments, comment);
    }
    for review in &snapshot.reviews {
        seen.note(review);
        seen.read(ReportedIn::Reviews, review);
    }
    // Only a check that reports a result shows that its bot takes part: an
    // app also runs checks that are no review.
    let checks = snapshot.checks.iter().flatten();
    for report in checks.filter_map(|c| c.report.as_ref()) {
        seen.read(ReportedIn::Checks, report);
    }
    let bots = seen
        .tracks
        .into_iter()
        .map(|(name, mut track)| {
            track.settle();
            BotStatus {
                bot: name.to_owned(),
                state: match track.latest {
                    Some(latest) => Progress::Done(latest.state),
                    None if track.spec.outcome.is_empty() => Progress::Unknown,
                    None => Progress::Waiting,
                },
                url: track
                    .latest
                    .map(|l| l.comment.url.clone())
                    .filter(|url| !url.is_empty()),
                passes: track.passes,
            }
        })
        .collect();
    Status {
        head: snapshot.pull.head.clone(),
        bots,
        open_threads,
        warning: snapshot
            .checks
            .as_ref()
            .err()
            .map(|err| format!("{err}; results that bots report in checks are missing")),
    }
}
