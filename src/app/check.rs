//! Finds the findings that repeat a rejected one and answers them like it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::Serialize;

use super::finding::{Finding, lookup, missing, parts};
use super::{Answer, Ctx, FindingId, entry, not_in, post_reply, resolve};
use crate::bots::{Bots, CommentKind, Place};
use crate::forge::{Comment, Forge};
use crate::matcher::{self, Candidate, FindingText, LlmBackend, MatchRequest, normalize};
use crate::store::{self, Entry, Kind};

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
    check_findings(ctx, llm, &entries, &findings, dry_run).await
}

/// Like `check` without IDs, but skips the findings in `seen`.
pub async fn check_new<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    seen: &BTreeSet<String>,
    dry_run: bool,
) -> Result<Report> {
    let entries = ctx.store.load(ctx.pr)?;
    let mut findings = to_check(ctx, &entries, &[]).await?;
    findings.retain(|f| !seen.contains(&f.id()));
    check_findings(ctx, llm, &entries, &findings, dry_run).await
}

/// Checks `findings` against the rejected ones among `entries`.
async fn check_findings<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    entries: &[Entry],
    findings: &[Finding],
    dry_run: bool,
) -> Result<Report> {
    let candidates: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            e.kind == Kind::Rejected && e.same_as.is_none() && !normalize(&e.finding).is_empty()
        })
        .collect();

    // The candidate each repeat repeats, and why.
    let mut repeats: BTreeMap<String, (&Entry, String)> = BTreeMap::new();
    for finding in findings {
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
    for finding in findings {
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
                post_reply(ctx, finding, &reply).await?;
                let mut entry = entry(ctx.config, finding, Answer::Rejected { reason: &reason });
                entry.same_as = Some(root.id.clone());
                // Recorded before the thread is resolved, so a failure there
                // does not answer it again.
                ctx.store.append(ctx.pr, &entry)?;
                resolve(ctx, finding).await?;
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
            let found = lookup(bots, &threads, &comments, &reviews, id);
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
    for comment in comments.iter().filter(|c| {
        bot(c).is_some_and(|(_, spec)| spec.classify_issue_comment(&c.body) == CommentKind::Finding)
    }) {
        let split = parts(bots, comment, Place::IssueComments);
        if split.is_empty() {
            findings.push(Finding::Comment(comment.clone()));
        } else {
            findings.extend(split);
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
