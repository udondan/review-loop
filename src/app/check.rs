//! Finds the findings that repeat a rejected one and answers them like it.

use std::collections::BTreeSet;

use anyhow::Result;
use serde::Serialize;

use super::answer::{Answer, entry, post_reply, resolve};
use super::finding::{Finding, lookup, missing, parts, stands_alone};
use super::matching::{Matches, Source, matches};
use super::{Ctx, FindingId, not_in};
use crate::bots::{Bots, CommentKind, Place};
use crate::forge::{Comment, Forge};
use crate::matcher::LlmBackend;
use crate::rules;
use crate::store::{self, Entry};

/// What `check` found out about a finding.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checked {
    pub id: String,
    pub url: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    /// The rejected finding this one repeats.
    pub same_as: Option<String>,
    /// The rule that covers the finding.
    pub rule: Option<String>,
    /// The reason the repeated finding was rejected with, or the reply of
    /// the rule.
    pub reason: Option<String>,
    /// Why the finding is a repeat.
    pub why: Option<String>,
}

impl Checked {
    /// Whether the finding repeats a rejected one or a rule covers it.
    pub fn answered(&self) -> bool {
        self.same_as.is_some() || self.rule.is_some()
    }
}

/// The result of `check`.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub checked: Vec<Checked>,
    /// Set when the language model failed, so only findings with the same
    /// text were recognized.
    pub warning: Option<String>,
}

/// Checks findings against the rejected ones and the rules: by default the open threads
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

/// Checks `findings` against the rejected ones among `entries` and the
/// rules.
async fn check_findings<F: Forge, L: LlmBackend>(
    ctx: &Ctx<'_, F>,
    llm: Option<&L>,
    entries: &[Entry],
    findings: &[Finding],
    dry_run: bool,
) -> Result<Report> {
    let bots = Bots::new(&ctx.config.bots);
    let rules = rules::effective(&ctx.config.rules);
    let Matches { found, warning } = matches(bots, llm, entries, &rules, findings).await;
    let mut checked = Vec::new();
    for finding in findings {
        let (path, line) = finding.place();
        let id = finding.id();
        let mut result = Checked {
            url: finding.comment().url.clone(),
            path,
            line,
            same_as: None,
            rule: None,
            reason: None,
            why: None,
            id,
        };
        if let Some((source, why)) = found.get(&result.id) {
            if !answer_match(ctx, finding, *source, dry_run, &mut result).await? {
                continue;
            }
            result.why = Some(why.clone());
        }
        checked.push(result);
    }
    Ok(Report { checked, warning })
}

/// Answers `finding` like what it repeats, unless `dry_run`, and notes it in
/// `result`. `false` if another command answered it or corrected what it
/// repeats in the meantime; the next check sees that.
async fn answer_match<F: Forge>(
    ctx: &Ctx<'_, F>,
    finding: &Finding,
    source: Source<'_>,
    dry_run: bool,
    result: &mut Checked,
) -> Result<bool> {
    let replies = &ctx.config.replies;
    let (reply, reason) = match source {
        Source::Rejected(root) => {
            let reason = root.reason.clone().unwrap_or_default();
            result.same_as = Some(root.id.clone());
            (replies.repeat(&root.url, &reason), reason)
        }
        Source::Rule(rule) => {
            result.rule = Some(rule.id.clone());
            (replies.rule(&rule.reply, &rule.id), rule.reply.clone())
        }
    };
    if !dry_run {
        // Matching takes a while; `reject` or `fixed` may have answered it
        // since the entries were read.
        let _lock = ctx.store.lock(ctx.pr).await?;
        let entries = ctx.store.load(ctx.pr)?;
        if store::find(&entries, &result.id).is_some() {
            return Ok(false);
        }
        // Nor may it get an answer that was corrected meanwhile.
        if let Source::Rejected(root) = source
            && store::find(&entries, &root.id) != Some(root)
        {
            return Ok(false);
        }
        post_reply(ctx, finding, &reply).await?;
        let mut entry = entry(ctx.config, finding, Answer::Rejected { reason: &reason });
        entry.same_as.clone_from(&result.same_as);
        entry.rule.clone_from(&result.rule);
        // Recorded before the thread is resolved, so a failure there does
        // not answer it again.
        ctx.store.append(ctx.pr, &entry)?;
        resolve(ctx, finding).await?;
    }
    result.reason = Some(reason);
    Ok(true)
}

/// The findings `check` looks at: `ids`, or every open finding of a bot that
/// is not recorded. A comment or review that holds several findings stands
/// for its parts.
pub(super) async fn to_check<F: Forge>(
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
    let bot = |c: &Comment| bots.author(c);
    // A result without the findings it names is one itself, until someone
    // answers it, perhaps from another machine.
    let alone: BTreeSet<u64> = comments
        .iter()
        .filter(|c| stands_alone(bots, c, &threads, &comments))
        .map(|c| c.id)
        .collect();
    let mut findings: Vec<Finding> = threads
        .into_iter()
        .filter(|t| !t.resolved && t.comments.first().is_some_and(|c| bot(c).is_some()))
        .map(Finding::Thread)
        .collect();
    for comment in comments.iter().filter(|c| {
        alone.contains(&c.id)
            || bot(c).is_some_and(|(_, spec)| {
                spec.classify_issue_comment(&c.body) == CommentKind::Finding
            })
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
