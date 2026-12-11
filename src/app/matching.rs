//! What a finding repeats: a rejected finding of the pull request or a rule.
//! First by the same text, the rejections before the rules, then with a
//! language model by meaning.

use std::collections::BTreeMap;

use super::finding::Finding;
use crate::bots::Bots;
use crate::matcher::{self, Candidate, FindingText, LlmBackend, MatchRequest, normalize};
use crate::rules::Rule;
use crate::store::{Entry, Kind};

/// The prefix of the candidate IDs of rules; IDs of findings are numbers.
const RULE_PREFIX: &str = "rule:";

/// What a finding repeats.
#[derive(Debug, Clone, Copy)]
pub(super) enum Source<'a> {
    Rejected(&'a Entry),
    Rule(&'a Rule),
}

/// The findings that repeat something, by ID, with what and why.
#[derive(Debug, Default)]
pub(super) struct Matches<'a> {
    pub found: BTreeMap<String, (Source<'a>, String)>,
    /// Set when the language model failed.
    pub warning: Option<String>,
}

/// A finding with what a rule is matched by.
struct Subject<'f> {
    finding: &'f Finding,
    id: String,
    text: String,
    bot: Option<String>,
    path: Option<String>,
}

impl Subject<'_> {
    fn covered_by(&self, rule: &Rule) -> bool {
        rule.applies(self.bot.as_deref(), self.path.as_deref())
    }
}

/// Matches `findings` against the rejected ones among `entries`, then against
/// `rules`.
pub(super) async fn matches<'a, L: LlmBackend>(
    bots: Bots<'_>,
    llm: Option<&L>,
    entries: &'a [Entry],
    rules: &[&'a Rule],
    findings: &[Finding],
) -> Matches<'a> {
    let candidates: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            e.kind == Kind::Rejected
                && e.same_as.is_none()
                && e.rule.is_none()
                && !normalize(&e.finding).is_empty()
        })
        .collect();
    let subjects: Vec<Subject<'_>> = findings
        .iter()
        .map(|finding| Subject {
            finding,
            id: finding.id(),
            text: normalize(finding.text()),
            bot: finding
                .comment()
                .author
                .as_deref()
                .and_then(|a| bots.identify(a))
                .map(|(name, _)| name.to_owned()),
            path: finding.place().0,
        })
        // An empty text says nothing, so it repeats nothing.
        .filter(|s| !s.text.is_empty())
        .collect();

    let mut matches = Matches::default();
    for subject in &subjects {
        if let Some(source) = same_text(subject, &candidates, rules) {
            matches
                .found
                .insert(subject.id.clone(), (source, "same text".to_owned()));
        }
    }
    let rest: Vec<&Subject<'_>> = subjects
        .iter()
        .filter(|s| !matches.found.contains_key(&s.id))
        .collect();
    let rules: Vec<&Rule> = rules
        .iter()
        .copied()
        .filter(|r| rest.iter().any(|s| s.covered_by(r)))
        .collect();
    let Some(llm) =
        llm.filter(|_| !rest.is_empty() && (!candidates.is_empty() || !rules.is_empty()))
    else {
        return matches;
    };
    let request = request(&candidates, &rules, &rest);
    match llm.match_findings(&request).await {
        Ok(response) => {
            for (finding, (id, why)) in matcher::repeats(&request, &response) {
                let source = match id.strip_prefix(RULE_PREFIX) {
                    Some(id) => rules
                        .iter()
                        .find(|r| r.id == id)
                        .filter(|r| rest.iter().any(|s| s.id == finding && s.covered_by(r)))
                        .map(|r| Source::Rule(r)),
                    None => candidates
                        .iter()
                        .find(|c| c.id == id)
                        .map(|c| Source::Rejected(c)),
                };
                if let Some(source) = source {
                    matches.found.insert(finding, (source, why));
                }
            }
        }
        Err(err) => {
            matches.warning = Some(format!(
                "the language model failed, so only findings with the same text are repeats: {err:#}"
            ));
        }
    }
    matches
}

/// The rejected finding, or else the rule, with the same text as `subject`.
fn same_text<'a>(
    subject: &Subject<'_>,
    candidates: &[&'a Entry],
    rules: &[&'a Rule],
) -> Option<Source<'a>> {
    let rejected = candidates
        .iter()
        .find(|c| normalize(&c.finding) == subject.text)
        .map(|c| Source::Rejected(c));
    rejected.or_else(|| {
        rules
            .iter()
            .find(|r| {
                subject.covered_by(r)
                    && r.example
                        .as_deref()
                        .is_some_and(|e| normalize(e) == subject.text)
            })
            .map(|r| Source::Rule(r))
    })
}

fn request(candidates: &[&Entry], rules: &[&Rule], findings: &[&Subject<'_>]) -> MatchRequest {
    let rejected = candidates.iter().map(|e| Candidate {
        id: e.id.clone(),
        path: e.path.clone(),
        line: e.line,
        finding: e.finding.clone(),
        reason: e.reason.clone().unwrap_or_default(),
    });
    let rules = rules.iter().map(|r| Candidate {
        id: format!("{RULE_PREFIX}{}", r.id),
        path: None,
        line: None,
        finding: match &r.example {
            Some(example) => format!("{}\n\nFor example:\n{example}", r.description),
            None => r.description.clone(),
        },
        reason: r.reply.clone(),
    });
    MatchRequest {
        candidates: rejected.chain(rules).collect(),
        findings: findings
            .iter()
            .map(|s| {
                let (path, line) = s.finding.place();
                FindingText {
                    id: s.id.clone(),
                    path,
                    line,
                    finding: s.finding.text().to_owned(),
                }
            })
            .collect(),
    }
}
