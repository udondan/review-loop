//! Where the review of a pull request stands: what each bot came to for its
//! head, and which threads are open.

use std::collections::BTreeMap;

use anyhow::Result;
use jiff::Timestamp;
use serde::{Serialize, Serializer};

use super::Ctx;
use crate::bots::{BotSpec, Bots, Place, State};
use crate::forge::{Comment, Forge, Pull, Thread};

/// Where the review of a pull request stands.
#[derive(Debug, Serialize)]
pub struct Status {
    /// The commit at the head of the pull request.
    pub head: String,
    /// Every bot that took part, by name.
    pub bots: Vec<BotStatus>,
    pub open_threads: Vec<OpenThread>,
}

/// What a bot came to for the head of the pull request.
#[derive(Debug, Serialize)]
pub struct BotStatus {
    pub bot: String,
    pub state: Progress,
    /// The comment or review that reports it.
    pub url: Option<String>,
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

/// A bot and its latest result for the head, if it has one.
type Latest<'a> = (&'a BotSpec, Option<(&'a Comment, State)>);

/// The bots that took part, each with its latest result for the head.
struct Seen<'a> {
    bots: Bots<'a>,
    head: &'a str,
    /// When the head was committed: a result that names no commit counts for
    /// the head if it came later.
    since: Timestamp,
    latest: BTreeMap<&'a str, Latest<'a>>,
}

impl<'a> Seen<'a> {
    fn bot(&mut self, author: Option<&str>) -> Option<&mut Latest<'a>> {
        let (name, spec) = author.and_then(|a| self.bots.identify(a))?;
        Some(self.latest.entry(name).or_insert((spec, None)))
    }

    fn read(&mut self, place: Place, comment: &'a Comment) {
        let (head, since) = (self.head, self.since);
        let Some((spec, latest)) = self.bot(comment.author.as_deref()) else {
            return;
        };
        let Some(verdict) = spec.verdict(place, &comment.body) else {
            return;
        };
        let current = match verdict.commit.as_deref().or(comment.commit.as_deref()) {
            Some(commit) => head.starts_with(commit),
            None => comment.created_at >= since,
        };
        if current && latest.is_none_or(|(prev, _)| comment.created_at >= prev.created_at) {
            *latest = Some((comment, verdict.state));
        }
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
}

impl Snapshot {
    /// Reads the pull request.
    pub async fn read<F: Forge>(ctx: &Ctx<'_, F>) -> Result<Self> {
        let pull = ctx.forge.pull(ctx.pr).await?;
        Ok(Self {
            since: ctx.forge.commit_time(ctx.pr, &pull.head).await?,
            threads: ctx.forge.review_threads(ctx.pr).await?,
            comments: ctx.forge.issue_comments(ctx.pr).await?,
            reviews: ctx.forge.reviews(ctx.pr).await?,
            pull,
        })
    }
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
        latest: BTreeMap::new(),
    };
    let mut open_threads = Vec::new();
    for thread in &snapshot.threads {
        for comment in &thread.comments {
            seen.bot(comment.author.as_deref());
        }
        let Some(first) = thread.comments.first() else {
            continue;
        };
        if !thread.resolved {
            open_threads.push(OpenThread {
                id: first.id,
                bot: first
                    .author
                    .as_deref()
                    .and_then(|a| seen.bots.identify(a))
                    .map(|(name, _)| name.to_owned()),
                author: first.author.clone(),
                path: thread.path.clone(),
                line: thread.line,
                url: first.url.clone(),
            });
        }
    }
    for comment in &snapshot.comments {
        seen.read(Place::IssueComments, comment);
    }
    for review in &snapshot.reviews {
        seen.read(Place::Reviews, review);
    }
    let bots = seen
        .latest
        .into_iter()
        .map(|(name, (spec, latest))| BotStatus {
            bot: name.to_owned(),
            state: match latest {
                Some((_, state)) => Progress::Done(state),
                None if spec.outcome.is_empty() => Progress::Unknown,
                None => Progress::Waiting,
            },
            url: latest.map(|(comment, _)| comment.url.clone()),
        })
        .collect();
    Status {
        head: snapshot.pull.head.clone(),
        bots,
        open_threads,
    }
}
