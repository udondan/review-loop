//! The details of a pull request in three tabs.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::entry::{Check, Entry, Finding, List, Listed, Ready, Report};
use super::state::{Tone, joined, plural, say, tone};

/// What a tab says while its part is read; the page knows it by this text.
const READING: &str = "reading…";

/// A line of the checks or the findings. The page sends its index back.
#[derive(Debug, Clone, Default, Serialize)]
#[allow(clippy::struct_field_names)]
pub struct Line {
    pub tone: Tone,
    pub word: String,
    pub text: String,
    /// Of a finding: who raised it, where, and how it was answered.
    pub who: String,
    pub place: String,
    pub note: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub url: Option<String>,
}

/// A bot with how it reviewed.
#[derive(Debug, Serialize)]
pub struct BotLine {
    pub who: String,
    pub on: bool,
    /// Where its being on or off comes from.
    pub origin: String,
    pub tone: Tone,
    pub word: String,
    pub note: String,
}

/// A tab of lines; it tells while it is read and why it could not be.
#[derive(Debug, Default, Serialize)]
pub struct Section {
    pub rows: Vec<Line>,
    pub sum: String,
    pub error: Option<String>,
    pub more: Option<String>,
}

/// The bots: those on, those off that reviewed, and the names of those off
/// that never did.
#[derive(Debug, Default, Serialize)]
pub struct Bots {
    pub rows: Vec<BotLine>,
    pub off: Vec<BotLine>,
    pub quiet: Vec<String>,
    /// Whether they can be switched: not of a pull request that ended.
    pub switches: bool,
    /// Whether they were chosen for this checkout.
    pub local: bool,
    pub warnings: Vec<String>,
    pub sum: String,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Details {
    pub checks: Section,
    pub findings: Section,
    pub bots: Bots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    Checks,
    Findings,
    Bots,
}

/// What a finding says, in its first line without markup.
fn headline(text: &str) -> String {
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"<[^>]*>|!\[[^\]]*\]\([^)]*\)|[*`#]+|^>\s*").expect("a valid pattern")
    });
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("a valid pattern"));
    let plain = |line: &str| {
        let line = MARKUP.replace_all(line, "");
        LINK.replace_all(&line, "$1").trim().to_owned()
    };
    let line = text.lines().map(plain).find(|l| !l.is_empty());
    let line = line.unwrap_or_default();
    if line.chars().count() <= 160 {
        return line;
    }
    line.chars().take(159).chain(['…']).collect()
}

fn check_lines(ready: &Ready) -> Vec<Line> {
    let line = |check: &Check| {
        let (tone, word) = match check.state.as_str() {
            "failure" => (Tone::Failed, "failed"),
            "pending" => (Tone::Waiting, "running"),
            _ => (Tone::Ready, "passed"),
        };
        Line {
            tone,
            word: word.to_owned(),
            text: check.name.clone(),
            url: check.url.clone(),
            ..Line::default()
        }
    };
    let all = ready.checks.iter().chain(&ready.passed);
    let mut lines: Vec<_> = all.filter(|c| !c.skipped).map(line).collect();
    lines.sort_by_key(|line| line.tone);
    lines
}

/// A line with who raised a finding, where, and its page.
fn finding_line(finding: &Finding) -> Line {
    let who = finding.bot.as_ref().or(finding.author.as_ref());
    let place = match (&finding.path, finding.line) {
        (None, _) => "conversation".to_owned(),
        (Some(path), None) => path.clone(),
        (Some(path), Some(line)) => format!("{path}:{line}"),
    };
    Line {
        text: headline(finding.finding.as_deref().unwrap_or_default()),
        who: who.map_or("?", String::as_str).to_owned(),
        place,
        path: finding.path.clone(),
        line: finding.line,
        url: finding.url.clone(),
        ..Line::default()
    }
}

/// Open findings, open threads the report lacks, then the recorded ones with
/// their repeats counted.
fn finding_lines(report: Option<&Report>, threads: &[Finding]) -> Vec<Line> {
    let none = Report::default();
    let Report { open, entries } = report.unwrap_or(&none);
    let is_known = |t: &Finding| {
        open.iter()
            .any(|f| f.id == t.id || (f.url.is_some() && f.url == t.url))
    };
    let open = open.iter().chain(threads.iter().filter(|t| !is_known(t)));
    let open = open.map(|finding| Line {
        tone: Tone::Failed,
        word: "open".to_owned(),
        ..finding_line(finding)
    });
    let ids: HashSet<_> = entries.iter().map(|e| e.id.as_str()).collect();
    // What it repeats, if that is listed too.
    let origin = |e: &Finding| {
        let same = e.same_as.clone();
        same.filter(|same| ids.contains(same.as_str()))
    };
    let recorded = entries.iter().filter(|e| origin(e).is_none()).map(|entry| {
        let times = entries
            .iter()
            .filter(|e| origin(e).as_ref() == Some(&entry.id));
        let times = times.count();
        let rule = entry.rule.as_ref().map(|rule| format!("rule {rule}"));
        let again = (times > 0).then(|| format!("came back {times}×"));
        let sha = entry.fixed_sha.as_deref().unwrap_or_default();
        let sha: String = sha.chars().take(7).collect();
        let (tone, word) = if entry.kind == "fixed" {
            (Tone::Ready, format!("fixed {sha}").trim().to_owned())
        } else {
            (Tone::Off, "rejected".to_owned())
        };
        Line {
            tone,
            word,
            note: joined([rule.or_else(|| entry.reason.clone()), again]),
            ..finding_line(entry)
        }
    });
    open.chain(recorded).collect()
}

/// A bot with its state, its rounds, and where its being on or off comes from.
fn bot_line(bot: &Listed, source: &str) -> BotLine {
    let on = bot.is_on();
    let origin = match source {
        _ if bot.label => "label",
        "default" => "",
        source => source,
    };
    let line = BotLine {
        who: bot.bot.clone(),
        on,
        origin: origin.to_owned(),
        tone: Tone::Off,
        word: if on { "on" } else { "off" }.to_owned(),
        note: "no review yet".to_owned(),
    };
    let Some(review) = &bot.review else {
        return line;
    };
    let (rounds, open) = (&review.rounds, review.findings.open);
    let ends = [
        (rounds.clean, "clean"),
        (rounds.findings, "with findings"),
        (rounds.quota, "over quota"),
        (rounds.error, "failed"),
        (rounds.declined, "declined"),
    ];
    let total: u32 = ends.iter().map(|(n, _)| n).sum();
    let ends: Vec<_> = ends
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, word)| format!("{n} {word}"))
        .collect();
    let reviews = plural(total as usize, "review");
    let reviews = [vec![reviews], ends].concat().join(", ");
    let reviews = reviews.replacen(", ", ": ", 1);
    let found = review.findings.total;
    BotLine {
        tone: if on {
            tone(&review.state, open)
        } else {
            Tone::Off
        },
        word: match review.state.as_str() {
            "findings" if open > 0 => format!("{open} open"),
            "findings" => "resolved".to_owned(),
            state => say(state).to_owned(),
        },
        note: joined([
            Some(reviews),
            (rounds.pending > 0).then(|| format!("{} pending", rounds.pending)),
            (found > 0).then(|| format!("{}, {open} open", plural(found, "finding"))),
        ]),
        ..line
    }
}

/// The bots of a list. Of a pull request that ended, only those on, and none
/// can be switched.
pub fn bots_of(list: Option<&List>, ended: bool) -> Bots {
    let none = List::default();
    let list = list.unwrap_or(&none);
    let (on, off): (Vec<_>, Vec<_>) = list.bots.iter().partition(|b| b.is_on());
    let (off, quiet): (Vec<_>, Vec<_>) = off
        .into_iter()
        .filter(|_| !ended)
        .partition(|b| b.review.is_some());
    let lines = |bots: Vec<&Listed>| bots.iter().map(|b| bot_line(b, &list.source)).collect();
    Bots {
        rows: lines(on),
        off: lines(off),
        quiet: quiet.iter().map(|b| b.bot.clone()).collect(),
        switches: !ended,
        local: !ended && list.source == "local",
        warnings: list.warnings.iter().chain(&list.warning).cloned().collect(),
        ..Bots::default()
    }
}

/// How many of each color there are, in words, or `none`.
fn sum(lines: &[Line], words: [(Tone, &str); 3], more: Option<&String>) -> String {
    let count = |(tone, word): (Tone, &str)| {
        let n = lines.iter().filter(|l| l.tone == tone).count();
        (n > 0).then(|| format!("{n} {word}"))
    };
    let parts: Vec<_> = words
        .into_iter()
        .filter_map(count)
        .chain(more.cloned())
        .collect();
    if parts.is_empty() {
        return "none".to_owned();
    }
    parts.join(", ")
}

/// What a tab says of its part: `sum` once it was read, that it is read, or
/// nothing if that failed.
fn told(is_read: bool, error: Option<&String>, sum: String) -> String {
    match (is_read, error) {
        (true, _) => sum,
        (false, None) => READING.to_owned(),
        (false, Some(_)) => String::new(),
    }
}

const CHECKS: [(Tone, &str); 3] = [
    (Tone::Failed, "failed"),
    (Tone::Waiting, "running"),
    (Tone::Ready, "passed"),
];
const FINDINGS: [(Tone, &str); 3] = [
    (Tone::Failed, "open"),
    (Tone::Ready, "fixed"),
    (Tone::Off, "rejected"),
];

/// All of a pull request in three sections.
pub fn details(entry: Option<&Entry>) -> Details {
    let none = Entry::default();
    let entry = entry.unwrap_or(&none);
    let Some(ready) = &entry.ready else {
        let error = entry.error.as_ref();
        let section = || Section {
            sum: told(false, error, String::new()),
            error: error.cloned(),
            ..Section::default()
        };
        let Section { sum, error, .. } = section();
        return Details {
            checks: section(),
            findings: section(),
            bots: Bots {
                sum,
                error,
                ..bots_of(None, false)
            },
        };
    };
    let checks = check_lines(ready);
    let skipped = ready.passed.iter().filter(|c| c.skipped).count();
    let more = (skipped > 0).then(|| format!("{skipped} skipped"));
    let findings = finding_lines(entry.report.as_ref(), &ready.open_threads);
    let bots = bots_of(entry.list.as_ref(), ready.closed);
    let (report_error, list_error) = (entry.report_error.as_ref(), entry.list_error.as_ref());
    Details {
        checks: Section {
            sum: sum(&checks, CHECKS, more.as_ref()),
            rows: checks,
            error: None,
            more,
        },
        findings: Section {
            sum: told(
                entry.report.is_some(),
                report_error,
                sum(&findings, FINDINGS, None),
            ),
            rows: findings,
            error: report_error.cloned(),
            more: None,
        },
        bots: Bots {
            sum: told(
                entry.list.is_some(),
                list_error,
                bots.rows.len().to_string(),
            ),
            error: list_error.cloned(),
            ..bots
        },
    }
}

/// How many lines of a tab have a color, and what that means.
#[derive(Debug, Serialize)]
pub struct Count {
    pub tone: Tone,
    pub n: usize,
    pub word: &'static str,
}

/// What each tab holds, counted by color; a count of 0 is left out.
#[derive(Debug, Serialize)]
pub struct Tabs {
    pub checks: Vec<Count>,
    pub findings: Vec<Count>,
    pub bots: Vec<Count>,
}

fn counts(tones: &[Tone], words: &[(Tone, &'static str)]) -> Vec<Count> {
    words
        .iter()
        .map(|&(tone, word)| Count {
            tone,
            n: tones.iter().filter(|t| **t == tone).count(),
            word,
        })
        .filter(|count| count.n > 0)
        .collect()
}

pub fn tabs(entry: Option<&Entry>) -> Tabs {
    let none = Ready::default();
    let ready = entry.and_then(|e| e.ready.as_ref()).unwrap_or(&none);
    let report = entry.and_then(|e| e.report.as_ref());
    let tones = |lines: Vec<Line>| lines.iter().map(|l| l.tone).collect::<Vec<_>>();
    // The active bots, known before their rounds are read.
    let bots: Vec<_> = ready.bots.iter().map(|b| ready.tone_of(b)).collect();
    Tabs {
        checks: counts(&tones(check_lines(ready)), &CHECKS),
        findings: counts(
            &tones(finding_lines(report, &ready.open_threads)),
            &FINDINGS,
        ),
        bots: counts(
            &bots,
            &[
                (Tone::Failed, "with open findings or failed"),
                (Tone::Waiting, "working"),
                (Tone::Ready, "done"),
                (Tone::Off, "declined or waived"),
            ],
        ),
    }
}

/// The tab to show: the one chosen, else the one that tells what blocks the
/// pull request or, once it ended, what was found.
pub fn tab_of(chosen: Option<Tab>, entry: Option<&Entry>) -> Tab {
    if let Some(tab) = chosen {
        return tab;
    }
    let Some(ready) = entry.and_then(|e| e.ready.as_ref()) else {
        return Tab::Bots;
    };
    if ready.closed {
        return Tab::Findings;
    }
    if ready.checks.iter().any(|c| c.state == "failure") {
        return Tab::Checks;
    }
    let report = entry.and_then(|e| e.report.as_ref());
    let findings = finding_lines(report, &ready.open_threads);
    if findings.iter().any(|f| f.tone == Tone::Failed) {
        return Tab::Findings;
    }
    Tab::Bots
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::state::tests::entry;
    use super::*;

    #[test]
    fn a_headline_is_the_first_line_without_markup() {
        let got = headline("\n<br>\n> ![P1](x) **[`x`](https://y) breaks**\nmore");
        assert_eq!(got, "x breaks");
        let long = headline(&"é".repeat(161));
        assert!(long.ends_with("é…") && long.chars().count() == 160);
    }

    #[test]
    fn findings_come_in_order_threads_once_and_repeats_counted() {
        let entry = entry(json!({
            "ready": {
                "passed": [{ "name": "a", "state": "success" }, { "name": "b", "state": "success", "skipped": true }],
                "checks": [{ "name": "p", "state": "pending" }, { "name": "f", "state": "failure" }],
                "open_threads": [
                    { "id": 9, "bot": "codex", "url": "u9" },
                    { "id": 10, "author": "ann", "path": "b.rs", "url": "u10" },
                ],
            },
            "report": {
                "open": [{ "id": "9", "bot": "codex", "path": "a.rs", "line": 3, "url": "u9" }],
                "entries": [
                    { "id": "1", "kind": "rejected", "bot": "codex", "reason": "no", "finding": "**<sub>P1</sub> `x` breaks**\n\nlong" },
                    { "id": "2", "kind": "rejected", "same_as": "1" },
                    { "id": "3", "kind": "fixed", "bot": "claude", "fixed_sha": "abcdef012" },
                    { "id": "4", "kind": "rejected", "rule": "r", "reason": "why" },
                ],
            },
        }));
        let got = details(Some(&entry));
        let names: Vec<_> = got.checks.rows.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(names, ["f", "p", "a"]);
        assert_eq!(got.checks.sum, "1 failed, 1 running, 1 passed, 1 skipped");
        let line = |l: &Line| [&*l.who, &l.place, &l.word, &l.text, &l.note].join("|");
        let lines: Vec<_> = got.findings.rows.iter().map(line).collect();
        assert_eq!(
            lines,
            [
                "codex|a.rs:3|open||",
                "ann|b.rs|open||",
                "codex|conversation|rejected|P1 x breaks|no · came back 1×",
                "claude|conversation|fixed abcdef0||",
                "?|conversation|rejected||rule r",
            ]
        );
        assert_eq!(got.findings.sum, "2 open, 1 fixed, 2 rejected");
        assert_eq!(got.bots.sum, READING);
    }

    #[test]
    fn bots_tell_their_rounds_and_what_could_not_be_read() {
        let review = json!({
            "state": "findings",
            "rounds": { "clean": 1, "findings": 2, "pending": 1 },
            "findings": { "total": 5, "open": 2 },
        });
        let list = json!({ "source": "local", "warning": "w", "bots": [
            { "bot": "codex", "active": "on", "review": review },
            { "bot": "old", "active": "off", "review": review },
            { "bot": "never", "active": "off" },
            { "bot": "new", "active": "on", "label": true },
            { "bot": "done", "active": "on", "review": { "state": "findings" } },
        ] });
        let open = json!({ "ready": {}, "list": list, "report_error": "boom" });
        let got = details(Some(&entry(open)));
        let line = |b: &BotLine| format!("{} {} {}: {}", b.who, b.origin, b.word, b.note);
        let lines: Vec<_> = got.bots.rows.iter().map(line).collect();
        assert_eq!(
            lines,
            [
                "codex local 2 open: 3 reviews: 1 clean, 2 with findings · 1 pending · 5 findings, 2 open",
                "new label on: no review yet",
                "done local resolved: 0 reviews",
            ]
        );
        assert_eq!(got.bots.off[0].who, "old");
        assert_eq!(
            (&got.bots.quiet[..], &got.bots.warnings[..]),
            (&["never".to_owned()][..], &["w".to_owned()][..])
        );
        assert!(got.bots.switches && got.bots.local);
        assert_eq!(got.findings.error.as_deref(), Some("boom"));
        assert_eq!(
            (got.findings.sum.as_str(), got.checks.sum.as_str()),
            ("", "none")
        );

        let ended = details(Some(&entry(
            json!({ "ready": { "closed": true }, "list": list }),
        )))
        .bots;
        assert!(ended.off.is_empty() && ended.quiet.is_empty() && !ended.switches && !ended.local);
        let gone = details(Some(&entry(json!({ "error": "gone" }))));
        assert_eq!(gone.checks.error.as_deref(), Some("gone"));
        assert_eq!(details(None).bots.sum, READING);
    }

    #[test]
    fn tabs_count_by_color_and_the_first_one_tells_what_blocks() {
        let failed = entry(json!({
            "ready": {
                "checks": [{ "name": "f", "state": "failure" }, { "name": "p", "state": "pending" }],
                "passed": [{ "name": "a", "state": "success" }, { "name": "s", "skipped": true }],
                "bots": [{ "bot": "codex", "state": "findings" }, { "bot": "claude", "state": "clean" }, { "bot": "x", "state": "quota", "waived": true }],
                "open_threads": [{ "id": 1, "bot": "codex", "url": "u" }],
            },
            "report": { "entries": [{ "id": "2", "kind": "fixed" }, { "id": "3", "kind": "rejected" }] },
        }));
        let text = |counts: Vec<Count>| {
            let one = |c: &Count| format!("{:?}{}", c.tone, c.n);
            counts.iter().map(one).collect::<String>()
        };
        let got = tabs(Some(&failed));
        assert_eq!(text(got.checks), "Failed1Waiting1Ready1");
        assert_eq!(text(got.findings), "Failed1Ready1Off1");
        assert_eq!(text(got.bots), "Failed1Ready1Off1");
        assert!(tabs(None).bots.is_empty());

        assert_eq!(tab_of(None, Some(&failed)), Tab::Checks);
        assert_eq!(tab_of(Some(Tab::Bots), Some(&failed)), Tab::Bots);
        let tab = |ready| tab_of(None, Some(&entry(json!({ "ready": ready }))));
        assert_eq!(tab(json!({ "open_threads": [{ "id": 1 }] })), Tab::Findings);
        assert_eq!(tab(json!({})), Tab::Bots);
        assert_eq!(tab(json!({ "closed": true })), Tab::Findings);
        assert_eq!(tab_of(None, None), Tab::Bots);
    }
}
