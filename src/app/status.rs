//! Where the review of a pull request stands: what each bot came to for its
//! head, and which threads are open.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use futures_util::{StreamExt, TryStreamExt, stream};
use jiff::Timestamp;
use serde::{Serialize, Serializer};

use super::Ctx;
use super::finding::{is_answered, stands_alone};
use crate::bots::{BotSpec, Bots, ReportedIn, State, Verdict};
use crate::forge::{Check, Comment, Forbidden, Forge, Pull, Thread};

/// How many calls for earlier commits run at the same time: enough to save
/// most of the waiting, few enough for the secondary rate limits of GitHub.
const AT_ONCE: usize = 4;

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
    /// The earlier commit whose result counts for the head, as both change
    /// the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// When its latest result was reported or, while it is reviewing, when
    /// it last showed that.
    #[serde(skip)]
    pub at: Option<Timestamp>,
}

/// How far the review of a bot is for the head of the pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// No result for the head yet.
    Waiting,
    /// No result for the head yet, but the bot shows that it reviews it.
    Reviewing,
    /// Its adapter does not say how its results look.
    Unknown,
    /// The latest result for the head.
    Done(State),
}

impl Progress {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Reviewing => "reviewing",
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

/// A review thread that is not resolved, or a comment with a result that is
/// a finding itself and has no answer.
#[derive(Debug, Serialize)]
pub struct OpenThread {
    /// The ID of its first comment, or of the comment.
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
    /// When it last showed that it reviews the head.
    working: Option<Timestamp>,
    /// The latest quota of an earlier head: it holds for the head until the
    /// bot reports or shows something else.
    quota: Option<Reported<'a>>,
    /// When it last reported something else than a quota for an earlier head.
    resumed: Option<Timestamp>,
}

/// A result, and when it was reported.
#[derive(Clone, Copy)]
struct Reported<'a> {
    comment: &'a Comment,
    state: State,
    at: Timestamp,
    /// The earlier commit it is for, if it is not for the head.
    commit: Option<&'a str>,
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
        if self.latest.is_none()
            && let Some(quota) = self.quota
            && self
                .resumed
                .max(self.working)
                .is_none_or(|at| at < quota.at)
        {
            self.latest = Some(quota);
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
    /// The earlier commits that change the same as the head.
    same: &'a BTreeSet<String>,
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
            working: None,
            quota: None,
            resumed: None,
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

    /// Notes that the author of `comment` reviews the head, if the comment
    /// shows it.
    fn work(&mut self, place: ReportedIn, comment: &Comment) {
        self.work_on(comment, |spec| spec.working(place, &comment.body));
    }

    /// Notes that the bot of the running check `check` reviews the head, if
    /// the check shows it.
    fn work_check(&mut self, check: &Check) {
        if let Some(running) = &check.running {
            self.work_on(running, |spec| {
                spec.is_working_check(&check.name, &running.body)
                    .then_some(None)
            });
        }
    }

    /// Notes that the author of `comment` reviews the head, if `shows` tells
    /// that it shows a review, and the comment or the commit it names is for
    /// the head.
    fn work_on(&mut self, comment: &Comment, shows: impl Fn(&BotSpec) -> Option<Option<String>>) {
        let Some((name, spec)) = self.bot(comment) else {
            return;
        };
        let Some(named) = shows(spec) else {
            return;
        };
        let for_head = match comment.commit.as_deref().or(named.as_deref()) {
            Some(commit) => self.head.starts_with(commit),
            None => comment.updated_at >= self.since,
        };
        if for_head {
            let working = &mut self.track(name, spec).working;
            *working = (*working).max(Some(comment.updated_at));
        }
    }

    /// Reads the result `comment` reports, if it reports one.
    fn read(&mut self, place: ReportedIn, comment: &'a Comment) {
        if let Some((name, spec)) = self.bot(comment)
            && let Some(verdict) = spec.verdict(place, &comment.body)
        {
            self.count(name, spec, comment, &verdict);
        }
    }

    /// Reads the result the check run `check` reports, if it reports one.
    fn read_check(&mut self, check: &'a Check) {
        if let Some(report) = &check.report
            && let Some((name, spec)) = self.bot(report)
            && let Some(verdict) = spec.check_verdict(&check.name, check.skipped, &report.body)
        {
            self.count(name, spec, report, &verdict);
        }
    }

    /// Counts the result `verdict` that `comment` of the bot `name` reports.
    fn count(&mut self, name: &'a str, spec: &'a BotSpec, comment: &'a Comment, verdict: &Verdict) {
        let (head, since, same) = (self.head, self.since, self.same);
        let track = self.track(name, spec);
        let earlier = match verdict.commit.as_deref().or(comment.commit.as_deref()) {
            Some(commit) if head.starts_with(commit) => Some(None),
            Some(commit) if spec.ready.same_changes => {
                same.get(commit).map(|commit| Some(commit.as_str()))
            }
            None if comment.created_at >= since => Some(None),
            _ => None,
        };
        // A comment that names its commit is edited for each review.
        let at = if verdict.commit.is_some() {
            comment.updated_at
        } else {
            comment.created_at
        };
        let Some(earlier) = earlier else {
            if verdict.state == State::Quota {
                let quota = Reported {
                    commit: None,
                    comment,
                    state: verdict.state,
                    at,
                };
                keep_latest(&mut track.quota, quota);
            } else {
                track.resumed = track.resumed.max(Some(at));
            }
            return;
        };
        let new = Reported {
            commit: earlier,
            comment,
            state: verdict.state,
            at,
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
    /// The earlier commits of the pull request that change the same as the
    /// head, as far as bots that count them name them or they were heads.
    pub same: BTreeSet<String>,
    /// The checks of the earlier heads in `same`.
    pub earlier_checks: Vec<Check>,
}

impl Snapshot {
    /// Reads the pull request. Only the pull request itself comes first, as
    /// it tells the head; the rest is read at the same time.
    pub async fn read<F: Forge>(ctx: &Ctx<'_, F>) -> Result<Self> {
        let pull = ctx.forge.pull(ctx.pr).await?;
        let checks = async {
            match ctx.forge.checks(ctx.pr, &pull.head).await {
                Ok(mut checks) => {
                    claim(ctx, &mut checks).await?;
                    Ok(Ok(checks))
                }
                Err(err) => err.downcast::<Forbidden>().map(Err),
            }
        };
        // Boxed, as the reads together make a large future.
        let (since, threads, comments, reviews, checks) = Box::pin(async {
            tokio::try_join!(
                ctx.forge.commit_time(ctx.pr, &pull.head),
                ctx.forge.review_threads(ctx.pr),
                ctx.forge.issue_comments(ctx.pr),
                ctx.forge.reviews(ctx.pr),
                checks,
            )
        })
        .await?;
        let mut snapshot = Self {
            since,
            threads,
            comments,
            reviews,
            checks,
            pull,
            same: BTreeSet::new(),
            earlier_checks: Vec::new(),
        };
        Box::pin(snapshot.read_same(ctx)).await?;
        Ok(snapshot)
    }

    /// Finds the earlier commits that change the same as the head, and
    /// reads the checks of those that were heads. The calls for the earlier
    /// commits run [`AT_ONCE`] at a time.
    async fn read_same<F: Forge>(&mut self, ctx: &Ctx<'_, F>) -> Result<()> {
        let specs = &ctx.config.bots;
        if !specs.values().any(|s| s.enabled && s.ready.same_changes) {
            return Ok(());
        }
        // The commit of the base, unlike its branch, compares the same at
        // any time.
        let base = match self.pull.base_sha.as_str() {
            "" => &self.pull.base,
            sha => sha,
        };
        let head = &self.pull.head;
        let Some(changes) = ctx.forge.changes(ctx.pr, base, head).await? else {
            return Ok(());
        };
        // A commit can be the head more than once; its checks count once.
        let earlier: BTreeSet<String> =
            ctx.forge.earlier_heads(ctx.pr).await?.into_iter().collect();
        let mut candidates = self.named_commits(specs);
        candidates.extend(earlier.iter().cloned());
        candidates.retain(|commit| !head.starts_with(commit.as_str()));
        let compared: Vec<(String, Option<String>)> = stream::iter(candidates)
            .map(|commit| async move {
                let found = ctx.forge.changes(ctx.pr, base, &commit).await?;
                anyhow::Ok((commit, found))
            })
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        self.same.extend(
            compared
                .into_iter()
                .filter(|(_, found)| found.as_ref() == Some(&changes))
                .map(|(commit, _)| commit),
        );
        // Only the results of bots that count earlier commits: another bot
        // would take part by them without a result for the head.
        let bots = Bots::new(specs);
        let counts = |check: &Check| {
            check
                .report
                .as_ref()
                .and_then(|r| bots.author(r))
                .is_some_and(|(_, spec)| spec.ready.same_changes)
        };
        let heads: Vec<String> = earlier.intersection(&self.same).cloned().collect();
        let read: Vec<Vec<Check>> = stream::iter(heads)
            .map(|commit| async move {
                match ctx.forge.checks(ctx.pr, &commit).await {
                    Ok(mut checks) => {
                        claim(ctx, &mut checks).await?;
                        Ok(checks)
                    }
                    // The checks of the head already warn of it.
                    Err(err) => err.downcast::<Forbidden>().map(|_| Vec::new()),
                }
            })
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        self.earlier_checks
            .extend(read.into_iter().flatten().filter(counts));
        Ok(())
    }

    /// The commits that the results of bots that count earlier commits name.
    fn named_commits(&self, specs: &BTreeMap<String, BotSpec>) -> BTreeSet<String> {
        let bots = Bots::new(specs);
        let comments = self.comments.iter().map(|c| (ReportedIn::IssueComments, c));
        let reviews = self.reviews.iter().map(|c| (ReportedIn::Reviews, c));
        comments
            .chain(reviews)
            .filter_map(|(place, comment)| {
                let (_, spec) = bots.author(comment)?;
                let verdict = spec.verdict(place, &comment.body)?;
                spec.ready
                    .same_changes
                    .then(|| verdict.commit.or_else(|| comment.commit.clone()))?
            })
            .collect()
    }
}

/// Gives each check run that a bot claims by its name to that bot, as if
/// the bot had run it, with the messages of its annotations at the end of
/// what it says: an app such as GitHub Actions runs it for the bot.
pub(super) async fn claim<F: Forge>(ctx: &Ctx<'_, F>, checks: &mut [Check]) -> Result<()> {
    let bots = Bots::new(&ctx.config.bots);
    for check in checks {
        let Some(login) = bots
            .claimer(&check.name)
            .and_then(|(_, spec)| spec.logins.first())
        else {
            continue;
        };
        for comment in [&mut check.report, &mut check.running]
            .into_iter()
            .flatten()
        {
            comment.author = Some(login.clone());
            comment.author_id = None;
        }
        if let Some(report) = &mut check.report
            && check.annotations > 0
        {
            for message in ctx.forge.annotations(ctx.pr, report.id).await? {
                report.body.push('\n');
                report.body.push_str(&message);
            }
        }
    }
    Ok(())
}

/// Where the review of the pull request stands.
pub async fn status<F: Forge>(ctx: &Ctx<'_, F>) -> Result<Status> {
    Ok(summarize(&ctx.config.bots, &Snapshot::read(ctx).await?))
}

/// The latest result `comment` of a bot, if it is a finding itself that
/// nobody answered.
fn unanswered(bots: Bots<'_>, comment: &Comment, snapshot: &Snapshot) -> Option<OpenThread> {
    let comments = &snapshot.comments;
    let open = comments.iter().any(|c| std::ptr::eq(c, comment))
        && stands_alone(bots, comment, &snapshot.threads)
        && !is_answered(bots, comment, comments);
    open.then(|| OpenThread {
        id: comment.id,
        bot: bots.author(comment).map(|(name, _)| name.to_owned()),
        author: comment.author.clone(),
        path: None,
        line: None,
        url: comment.url.clone(),
    })
}

/// Where the review stands in `snapshot`, with the bots of `specs`.
pub fn summarize(specs: &BTreeMap<String, BotSpec>, snapshot: &Snapshot) -> Status {
    let mut seen = Seen {
        bots: Bots::new(specs),
        head: &snapshot.pull.head,
        since: snapshot.since,
        same: &snapshot.same,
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
        seen.work(ReportedIn::IssueComments, comment);
        seen.read(ReportedIn::IssueComments, comment);
    }
    for review in &snapshot.reviews {
        seen.note(review);
        seen.work(ReportedIn::Reviews, review);
        seen.read(ReportedIn::Reviews, review);
    }
    // Only a check that reports a result shows that its bot takes part: an
    // app also runs checks that are no review.
    let checks = snapshot.checks.iter().flatten();
    let checks = checks.chain(&snapshot.earlier_checks);
    for check in checks {
        seen.read_check(check);
    }
    for check in snapshot.checks.iter().flatten() {
        seen.work_check(check);
    }
    let known = seen.bots;
    let bots = seen
        .tracks
        .into_iter()
        .map(|(name, mut track)| {
            track.settle();
            let open = track
                .latest
                .and_then(|l| unanswered(known, l.comment, snapshot));
            open_threads.extend(open);
            BotStatus {
                bot: name.to_owned(),
                state: match track.latest {
                    Some(latest) => Progress::Done(latest.state),
                    None if track.spec.outcome.is_empty() => Progress::Unknown,
                    None if track.working.is_some() => Progress::Reviewing,
                    None => Progress::Waiting,
                },
                url: track
                    .latest
                    .map(|l| l.comment.url.clone())
                    .filter(|url| !url.is_empty()),
                passes: track.passes,
                commit: track.latest.and_then(|l| l.commit).map(str::to_owned),
                at: track.latest.map(|l| l.at).or(track.working),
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
