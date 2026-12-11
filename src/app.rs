//! The commands that answer findings, independent of the forge.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use anyhow::{Context, Result, anyhow, bail};
use jiff::Timestamp;
use serde::Serialize;

use crate::bots::{Bots, CommentKind, Part, Place};
use crate::config::Config;
use crate::forge::{Comment, Forge, Thread};
use crate::matcher::{self, Candidate, FindingText, LlmBackend, MatchRequest, normalize};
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

/// The ID of a finding: `<id>` for a review thread, by its first comment,
/// or a comment on the conversation; `<id>.<n>` for the `n`th finding in a
/// review or comment that holds several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FindingId {
    pub comment: u64,
    /// Counted from 1.
    pub part: Option<usize>,
}

impl FromStr for FindingId {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("{text:?} is not a finding: use <id> or <id>.<n>");
        let (comment, part) = match text.split_once('.') {
            Some((comment, part)) => {
                let part = part.parse().ok().filter(|&n| n > 0).ok_or_else(invalid)?;
                (comment, Some(part))
            }
            None => (text, None),
        };
        let comment = comment.parse().map_err(|_| invalid())?;
        Ok(Self { comment, part })
    }
}

impl fmt::Display for FindingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.part {
            Some(n) => write!(f, "{}.{n}", self.comment),
            None => write!(f, "{}", self.comment),
        }
    }
}

/// A finding on the pull request.
#[derive(Debug, Clone)]
enum Finding {
    /// A review thread, found by its first comment.
    Thread(Thread),
    /// A comment on the conversation.
    Comment(Comment),
    /// One finding in a review or comment that holds several.
    Part {
        comment: Comment,
        place: Place,
        n: usize,
        part: Part,
    },
}

impl Finding {
    fn comment(&self) -> &Comment {
        match self {
            Self::Thread(thread) => &thread.comments[0],
            Self::Comment(comment) | Self::Part { comment, .. } => comment,
        }
    }

    fn id(&self) -> String {
        match self {
            Self::Part { comment, n, .. } => format!("{}.{n}", comment.id),
            _ => self.comment().id.to_string(),
        }
    }

    fn text(&self) -> &str {
        match self {
            Self::Part { part, .. } => &part.text,
            _ => &self.comment().body,
        }
    }

    fn place(&self) -> (Option<String>, Option<u64>) {
        match self {
            Self::Thread(thread) => (thread.path.clone(), thread.line),
            Self::Comment(_) => (None, None),
            Self::Part { part, .. } => (part.path.clone(), part.line),
        }
    }
}

/// The findings in `comment` by the split rules of its bot, as `place`.
fn parts(bots: Bots<'_>, comment: &Comment, place: Place) -> Vec<Finding> {
    let Some((_, spec)) = comment.author.as_deref().and_then(|a| bots.identify(a)) else {
        return Vec::new();
    };
    spec.parts(place, &comment.body)
        .into_iter()
        .zip(1..)
        .map(|(part, n)| Finding::Part {
            comment: comment.clone(),
            place,
            n,
            part,
        })
        .collect()
}

/// The `n`th finding of the review or comment `id`.
fn part_of(bots: Bots<'_>, comments: &[Comment], place: Place, id: FindingId) -> Option<Finding> {
    let comment = comments.iter().find(|c| c.id == id.comment)?;
    parts(bots, comment, place).into_iter().nth(id.part? - 1)
}

/// What a finding is answered with.
#[derive(Debug, Clone, Copy)]
enum Answer<'a> {
    Rejected { reason: &'a str },
    Fixed { sha: &'a str, note: Option<&'a str> },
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

fn missing(pr: &PrRef, id: FindingId) -> anyhow::Error {
    match id.part {
        None => {
            anyhow!("{pr} has no review thread that starts with comment {id} and no comment {id}")
        }
        Some(n) => anyhow!(
            "{pr} has no comment or review {} with a finding {n}",
            id.comment
        ),
    }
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
        .identify(&author)
        .map(|(name, _)| name.to_owned());
    let source = match finding {
        Finding::Thread(_) => Source::Thread,
        Finding::Comment(_)
        | Finding::Part {
            place: Place::IssueComments,
            ..
        } => Source::IssueComment,
        Finding::Part {
            place: Place::Reviews,
            ..
        } => Source::ReviewBody,
    };
    let (path, line) = finding.place();
    let (kind, reason, fixed_sha) = match answer {
        Answer::Rejected { reason } => (Kind::Rejected, Some(reason.to_owned()), None),
        Answer::Fixed { sha, note } => (Kind::Fixed, note.map(str::to_owned), Some(sha.to_owned())),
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
        at: Timestamp::now(),
    }
}

/// Answers a finding on the pull request, resolves its thread and records it.
async fn answer<F: Forge>(ctx: &Ctx<'_, F>, id: FindingId, answer: Answer<'_>) -> Result<Entry> {
    not_recorded(ctx.store, ctx.pr, id)?;
    let finding = find(ctx, id).await?;
    let replies = &ctx.config.replies;
    let reply = match answer {
        Answer::Rejected { reason } => replies.rejected(reason),
        Answer::Fixed { sha, note } => replies.fixed(sha, note),
    };
    post(ctx, &finding, &reply).await?;
    let entry = entry(ctx.config, &finding, answer);
    ctx.store.append(ctx.pr, &entry)?;
    Ok(entry)
}

/// Posts `reply` to a finding and resolves its thread.
async fn post<F: Forge>(ctx: &Ctx<'_, F>, finding: &Finding, reply: &str) -> Result<()> {
    match finding {
        Finding::Thread(thread) => {
            let id = finding.comment().id;
            ctx.forge.reply_in_thread(ctx.pr, id, reply).await?;
            // Always: the thread may have been reopened since it was read.
            ctx.forge.resolve_thread(&thread.id).await
        }
        Finding::Comment(comment) => {
            let body = ctx.config.replies.comment(&comment.url, reply);
            ctx.forge.post_comment(ctx.pr, &body).await
        }
        Finding::Part { comment, part, .. } => {
            let body = ctx.config.replies.part(&comment.url, &part.text, reply);
            ctx.forge.post_comment(ctx.pr, &body).await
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

/// Marks the finding `id` as fixed in `sha`, by default the head of the pull
/// request.
pub async fn fixed<F: Forge>(
    ctx: &Ctx<'_, F>,
    id: FindingId,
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

/// What `check` found out about a finding.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checked {
    pub id: String,
    pub url: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    /// The rejected finding this one repeats; `None` for a new finding.
    pub same_as: Option<String>,
    /// The reason the repeated finding was rejected with.
    pub reason: Option<String>,
    /// Why the finding is a repeat.
    pub why: Option<String>,
}

/// The result of `check`.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub checked: Vec<Checked>,
    /// Set when the language model failed, so only findings with the same
    /// text were recognized.
    pub warning: Option<String>,
}

/// Checks findings against the rejected ones: by default the open threads
/// and conversation comments of bots that are not recorded yet. A finding
/// that repeats a rejected one is answered like it, resolved and recorded;
/// with `dry_run`, nothing is written.
pub async fn check<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    ids: &[FindingId],
    dry_run: bool,
) -> Result<Report> {
    let entries = ctx.store.load(ctx.pr)?;
    let findings = to_check(ctx, &entries, ids).await?;
    let candidates: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            e.kind == Kind::Rejected && e.same_as.is_none() && !normalize(&e.finding).is_empty()
        })
        .collect();

    // The candidate each repeat repeats, and why.
    let mut repeats: BTreeMap<String, (&Entry, String)> = BTreeMap::new();
    for finding in &findings {
        let text = normalize(finding.text());
        // An empty text says nothing, so it repeats nothing.
        let same = |c: &&&Entry| !text.is_empty() && normalize(&c.finding) == text;
        if let Some(candidate) = candidates.iter().find(same) {
            repeats.insert(finding.id(), (candidate, "same text".to_owned()));
        }
    }
    let rest: Vec<&Finding> = findings
        .iter()
        .filter(|f| !repeats.contains_key(&f.id()))
        .filter(|f| !normalize(f.text()).is_empty())
        .collect();
    let mut warning = None;
    if let Some(llm) = llm.filter(|_| !rest.is_empty() && !candidates.is_empty()) {
        let request = request(&candidates, &rest);
        match llm.match_findings(&request).await {
            Ok(response) => {
                let answered = matcher::repeats(&request, &response);
                repeats.extend(answered.into_iter().filter_map(|(finding, (id, why))| {
                    let candidate = candidates.iter().find(|c| c.id == id)?;
                    Some((finding, (*candidate, why)))
                }));
            }
            Err(err) => {
                warning = Some(format!(
                    "the language model failed, so only findings with the same text are repeats: {err:#}"
                ));
            }
        }
    }

    let mut checked = Vec::new();
    for finding in &findings {
        let comment = finding.comment();
        let (path, line) = finding.place();
        let id = finding.id();
        let repeat = repeats.get(&id);
        let mut result = Checked {
            id,
            url: comment.url.clone(),
            path,
            line,
            same_as: None,
            reason: None,
            why: None,
        };
        if let Some((root, why)) = repeat {
            let reason = root.reason.clone().unwrap_or_default();
            if !dry_run {
                let reply = ctx.config.replies.repeat(&root.url, &reason);
                post(ctx, finding, &reply).await?;
                let mut entry = entry(ctx.config, finding, Answer::Rejected { reason: &reason });
                entry.same_as = Some(root.id.clone());
                ctx.store.append(ctx.pr, &entry)?;
            }
            result.same_as = Some(root.id.clone());
            result.reason = Some(reason);
            result.why = Some(why.clone());
        }
        checked.push(result);
    }
    Ok(Report { checked, warning })
}

/// The findings `check` looks at: `ids`, or every open finding of a bot that
/// is not recorded. A comment or review that holds several findings stands
/// for its parts.
async fn to_check<F: Forge>(
    ctx: &Ctx<'_, F>,
    entries: &[Entry],
    ids: &[FindingId],
) -> Result<Vec<Finding>> {
    let bots = Bots::new(&ctx.config.bots);
    let threads = ctx.forge.review_threads(ctx.pr).await?;
    let comments = ctx.forge.issue_comments(ctx.pr).await?;
    let reviews = ctx.forge.reviews(ctx.pr).await?;
    if !ids.is_empty() {
        let mut findings = Vec::new();
        for (i, &id) in ids.iter().enumerate() {
            if ids[..i].contains(&id) {
                continue;
            }
            not_in(entries, id)?;
            let found = match id.part {
                None => threads
                    .iter()
                    .find(|t| t.comments.first().is_some_and(|c| c.id == id.comment))
                    .map(|t| Finding::Thread(t.clone()))
                    .or_else(|| {
                        let comment = comments.iter().find(|c| c.id == id.comment)?;
                        Some(Finding::Comment(comment.clone()))
                    }),
                Some(_) => part_of(bots, &comments, Place::IssueComments, id)
                    .or_else(|| part_of(bots, &reviews, Place::Reviews, id)),
            };
            findings.push(found.ok_or_else(|| missing(ctx.pr, id))?);
        }
        return Ok(findings);
    }
    let bot = |c: &Comment| c.author.as_deref().and_then(|a| bots.identify(a));
    let mut findings: Vec<Finding> = threads
        .into_iter()
        .filter(|t| !t.resolved && t.comments.first().is_some_and(|c| bot(c).is_some()))
        .map(Finding::Thread)
        .collect();
    for comment in &comments {
        let split = parts(bots, comment, Place::IssueComments);
        if !split.is_empty() {
            findings.extend(split);
        } else if bot(comment).is_some_and(|(_, spec)| {
            spec.classify_issue_comment(&comment.body) == CommentKind::Finding
        }) {
            findings.push(Finding::Comment(comment.clone()));
        }
    }
    for review in &reviews {
        findings.extend(parts(bots, review, Place::Reviews));
    }
    findings.retain(|f| store::find(entries, &f.id()).is_none());
    Ok(findings)
}

fn request(candidates: &[&Entry], findings: &[&Finding]) -> MatchRequest {
    MatchRequest {
        candidates: candidates
            .iter()
            .map(|e| Candidate {
                id: e.id.clone(),
                path: e.path.clone(),
                line: e.line,
                finding: e.finding.clone(),
                reason: e.reason.clone().unwrap_or_default(),
            })
            .collect(),
        findings: findings
            .iter()
            .map(|f| {
                let (path, line) = f.place();
                FindingText {
                    id: f.id(),
                    path,
                    line,
                    finding: f.text().to_owned(),
                }
            })
            .collect(),
    }
}
