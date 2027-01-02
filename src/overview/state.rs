//! How a pull request stands, from the JSON of `rlp ready`, and its card.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use super::entry::{Bot, Check, Entry, Ready};
use super::window::{Row, Session};

/// What is known of the pull requests, by their names.
pub type Entries = HashMap<String, Entry>;

/// How a pull request stands, in the order the overview lists them: what
/// needs attention first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Failed,
    /// It could not be read.
    Unknown,
    Waiting,
    Loading,
    Ready,
    Closed,
    Merged,
}

impl State {
    pub fn is_ended(self) -> bool {
        matches!(self, Self::Closed | Self::Merged)
    }

    fn as_str(self) -> &'static str {
        if self == Self::Merged {
            "merged"
        } else {
            "closed"
        }
    }
}

/// The color of something, by what it means.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Failed,
    Waiting,
    Ready,
    #[default]
    Off,
}

/// `n` of something, in words.
pub fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// Whether the state of a bot is that of a finished review.
fn is_reviewed(state: &str) -> bool {
    state == "findings" || state == "clean"
}

fn sign(state: &str, open: usize) -> &str {
    match state {
        _ if is_reviewed(state) => ["✓", "✗"][usize::from(open > 0)],
        "waiting" => "⏳",
        "reviewing" => "👀",
        "unknown" => "?",
        "quota" => "⏸",
        "error" => "❗",
        "declined" => "🚫",
        other => other,
    }
}

/// The state of a bot without a finished review, in words.
pub fn say(state: &str) -> &str {
    match state {
        "quota" => "over quota",
        "error" => "failed",
        other => other,
    }
}

/// The color of a bot in `state` with `open` findings.
pub fn tone(state: &str, open: usize) -> Tone {
    match state {
        _ if is_reviewed(state) && open == 0 => Tone::Ready,
        "findings" | "clean" | "quota" | "error" => Tone::Failed,
        "waiting" | "reviewing" => Tone::Waiting,
        _ => Tone::Off,
    }
}

impl Ready {
    /// How many findings of `bot` are open.
    pub fn open_of(&self, bot: &str) -> usize {
        let threads = self.open_threads.iter();
        threads.filter(|t| t.bot.as_deref() == Some(bot)).count()
    }

    /// The color of a bot the pull request waits for.
    pub fn tone_of(&self, bot: &Bot) -> Tone {
        if bot.waived {
            return Tone::Off;
        }
        tone(&bot.state, self.open_of(&bot.bot))
    }

    /// How many threads are open that none of its bots opened.
    fn people(&self) -> usize {
        let is_bot = |name: &str| self.bots.iter().any(|b| b.bot == name);
        let threads = self.open_threads.iter();
        threads
            .filter(|t| !t.bot.as_deref().is_some_and(is_bot))
            .count()
    }

    fn checks_in(&self, state: &str) -> Vec<&Check> {
        self.checks.iter().filter(|c| c.state == state).collect()
    }
}

/// How a pull request stands.
pub fn state_of(entry: Option<&Entry>) -> State {
    let Some(entry) = entry else {
        return State::Loading;
    };
    let Some(ready) = &entry.ready else {
        return if entry.error.is_some() {
            State::Unknown
        } else {
            State::Loading
        };
    };
    match ready {
        _ if ready.closed && ready.merged => State::Merged,
        _ if ready.closed => State::Closed,
        _ if ready.ready => State::Ready,
        _ if ready.conflict
            || ready.people() > 0
            || !ready.checks_in("failure").is_empty()
            || ready.bots.iter().any(|b| ready.tone_of(b) == Tone::Failed) =>
        {
            State::Failed
        }
        _ => State::Waiting,
    }
}

fn number(pr: &str) -> u64 {
    pr.rsplit('#')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// The rows in their order, each with how it stands: what needs attention
/// first, then the newest. A merged or closed one counts only while someone
/// works on it.
pub fn ordered<'a>(rows: &'a [Row], entries: &Entries) -> Vec<(&'a Row, State)> {
    let mut all: Vec<_> = rows
        .iter()
        .map(|row| (row, state_of(entries.get(&row.pr))))
        .filter(|(row, state)| !state.is_ended() || row.live)
        .collect();
    all.sort_by_key(|(row, state)| (*state, Reverse(number(&row.pr))));
    all
}

/// How many pull requests stand how.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub failed: usize,
    pub waiting: usize,
    pub ready: usize,
    pub unknown: usize,
}

pub fn totals(rows: &[(&Row, State)]) -> Totals {
    let count = |state| rows.iter().filter(|(_, s)| *s == state).count();
    Totals {
        failed: count(State::Failed),
        waiting: count(State::Waiting),
        ready: count(State::Ready),
        unknown: count(State::Unknown),
    }
}

/// A word in a colored box, with what it means.
#[derive(Debug, Serialize)]
pub struct Badge {
    pub text: String,
    pub tone: Tone,
    pub tip: String,
}

fn badge(text: impl Into<String>, tone: Tone, tip: impl Into<String>) -> Badge {
    Badge {
        text: text.into(),
        tone,
        tip: tip.into(),
    }
}

/// A worktree on a card.
#[derive(Debug, Serialize)]
pub struct TreeLink {
    pub text: String,
    pub tip: String,
    pub path: PathBuf,
}

/// An agent session on a card. The page gets no ID of it.
#[derive(Debug, Serialize)]
pub struct SessionLink {
    pub text: String,
    pub busy: bool,
    pub tip: String,
    #[serde(skip)]
    pub session: Session,
}

/// What a card shows: its state, which colors its number, the badges that say
/// why, and who works on it.
#[derive(Debug, Serialize)]
pub struct Card {
    pub pr: String,
    pub state: State,
    pub old: bool,
    pub name: String,
    pub title: String,
    pub checks: Vec<Badge>,
    pub merge: Vec<Badge>,
    pub bots: Vec<Badge>,
    pub error: Option<String>,
    pub trees: Vec<TreeLink>,
    pub sessions: Vec<SessionLink>,
}

/// The card of a pull request. `is_short` tells whether its number names it,
/// `place` where a session runs, in a word.
pub fn card(
    (row, state): (&Row, State),
    entry: Option<&Entry>,
    is_short: bool,
    place: impl Fn(&Session) -> Option<String>,
) -> Card {
    let ready = entry.and_then(|e| e.ready.as_ref());
    let title = ready.and_then(|r| r.title.as_ref()).or(row.title.as_ref());
    // That it ended is all there is to say.
    let (checks, merge, bots) = match ready {
        None => (vec![], vec![], vec![]),
        Some(_) if state.is_ended() => (vec![], vec![badge(state.as_str(), Tone::Off, "")], vec![]),
        Some(ready) => (
            check_badges(ready),
            merge_badges(ready),
            ready.bots.iter().map(|b| bot_badge(ready, b)).collect(),
        ),
    };
    let number = row.pr.find('#').filter(|_| is_short).unwrap_or(0);
    Card {
        pr: row.pr.clone(),
        state,
        old: entry.is_some_and(|e| e.old),
        // One of another repository names it, as in the plugin of Claude Code.
        name: row.pr[number..].to_owned(),
        title: title.cloned().unwrap_or_default(),
        checks,
        merge,
        bots,
        error: entry
            .filter(|_| state == State::Unknown)
            .and_then(|e| e.error.clone()),
        trees: row.trees.iter().map(|t| tree_link(&t.path)).collect(),
        sessions: row
            .sessions
            .iter()
            .filter(|s| s.running)
            .map(|s| session_link(s, place(s)))
            .collect(),
    }
}

fn tree_link(path: &std::path::Path) -> TreeLink {
    let name = path.file_name().unwrap_or(path.as_os_str());
    TreeLink {
        text: name.to_string_lossy().into_owned(),
        tip: path.display().to_string(),
        path: path.to_owned(),
    }
}

fn session_link(session: &Session, place: Option<String>) -> SessionLink {
    let short: String = session.id.chars().take(8).collect();
    let name = session.name.clone();
    let cwd = session.cwd.display().to_string();
    let tip = [place, session.status.clone(), Some(cwd)];
    SessionLink {
        text: name.unwrap_or_else(|| format!("{} {short}", session.agent)),
        busy: session.status.as_deref() == Some("busy"),
        tip: joined(tip),
        session: session.clone(),
    }
}

/// The parts there are, with a dot between.
pub fn joined(parts: impl IntoIterator<Item = Option<String>>) -> String {
    let parts: Vec<_> = parts
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(" · ")
}

fn check_badges(ready: &Ready) -> Vec<Badge> {
    let passed = ready.passed.iter().filter(|c| !c.skipped).collect();
    let all: [(Tone, &str, Vec<&Check>); 3] = [
        (Tone::Failed, "failed", ready.checks_in("failure")),
        (Tone::Waiting, "running", ready.checks_in("pending")),
        (Tone::Ready, "passed", passed),
    ];
    all.into_iter()
        .filter(|(_, _, checks)| !checks.is_empty())
        .map(|(tone, word, checks)| {
            let n = checks.len();
            let names: Vec<_> = checks.iter().map(|c| c.name.as_str()).collect();
            let tip = if tone == Tone::Ready {
                format!("{n} {word}")
            } else {
                format!("{n} {word}: {}", names.join(", "))
            };
            badge(n.to_string(), tone, tip)
        })
        .collect()
}

/// What keeps it from a merge, or that nothing does.
fn merge_badges(ready: &Ready) -> Vec<Badge> {
    let threads = ready.people();
    let tip = format!("{} of people", plural(threads, "open thread"));
    [
        (ready.ready, badge("✓ ready", Tone::Ready, "")),
        (
            ready.conflict,
            badge("💥 conflict", Tone::Failed, "conflict with its base"),
        ),
        (
            ready.behind,
            badge("⏬ behind", Tone::Waiting, "behind its base"),
        ),
        (
            threads > 0,
            badge(format!("💬 {threads}"), Tone::Failed, tip),
        ),
    ]
    .into_iter()
    .filter_map(|(is_so, badge)| is_so.then_some(badge))
    .collect()
}

fn bot_badge(ready: &Ready, bot: &Bot) -> Badge {
    let open = ready.open_of(&bot.bot);
    let count = (open > 0).then(|| format!(" {open}"));
    let streak = (!bot.ready && bot.passes > 0 && bot.needed > bot.passes)
        .then(|| format!(" {}/{}", bot.passes, bot.needed));
    let text = format!(
        "{} {}{}{}",
        bot.bot,
        sign(&bot.state, open),
        count.unwrap_or_default(),
        streak.unwrap_or_default()
    );
    let say = match bot.state.as_str() {
        "clean" => "no findings".to_owned(),
        "findings" if open > 0 => plural(open, "open finding"),
        "findings" => "all findings resolved".to_owned(),
        other => say(other).to_owned(),
    };
    let waived = if bot.waived { " (waived)" } else { "" };
    badge(
        text,
        ready.tone_of(bot),
        format!("{}: {say}{waived}", bot.bot),
    )
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub(crate) fn entry(value: Value) -> Entry {
        serde_json::from_value(value).unwrap()
    }

    fn row(pr: &str) -> Row {
        Row {
            pr: pr.into(),
            ..Row::default()
        }
    }

    #[test]
    fn states_order_and_totals() {
        let entries: Entries = [
            (1, json!({ "ready": { "ready": true } })),
            (
                2,
                json!({ "ready": { "checks": [{ "name": "c", "state": "failure" }] } }),
            ),
            (
                3,
                json!({ "ready": { "bots": [{ "bot": "codex", "state": "waiting" }] } }),
            ),
            (4, json!({ "ready": { "closed": true, "merged": true } })),
            (5, json!({ "ready": { "closed": true, "merged": true } })),
            (6, json!({ "error": "boom" })),
            (8, json!({})),
        ]
        .map(|(n, value)| (format!("me/app#{n}"), entry(value)))
        .into();
        let rows: Vec<_> = (1..=8)
            .map(|n| Row {
                live: n == 4,
                ..row(&format!("me/app#{n}"))
            })
            .collect();
        let got = ordered(&rows, &entries);
        let text: Vec<_> = got.iter().map(|(r, s)| format!("{} {s:?}", r.pr)).collect();
        assert_eq!(
            text,
            [
                "me/app#2 Failed",
                "me/app#6 Unknown",
                "me/app#3 Waiting",
                "me/app#8 Loading",
                "me/app#7 Loading",
                "me/app#1 Ready",
                "me/app#4 Merged"
            ]
        );
        let expected = Totals {
            failed: 1,
            waiting: 1,
            ready: 1,
            unknown: 1,
        };
        assert_eq!(totals(&got), expected);
    }

    fn texts(badges: &[Badge]) -> Vec<String> {
        let text = |b: &Badge| format!("{} {:?}", b.text, b.tone);
        badges.iter().map(text).collect()
    }

    #[test]
    fn a_card_says_how_it_stands() {
        let entry = entry(json!({ "ready": {
            "title": "T", "behind": true,
            "checks": [{ "name": "lint", "state": "failure" }, { "name": "build", "state": "pending" }],
            "passed": [{ "name": "a" }, { "name": "b", "skipped": true }],
            "bots": [
                { "bot": "codex", "state": "findings" },
                { "bot": "claude", "state": "clean", "passes": 1, "needed": 2 },
                { "bot": "x", "state": "quota", "waived": true },
                { "bot": "y", "state": "findings", "ready": true },
                { "bot": "z", "state": "new" },
            ],
            "open_threads": [{ "bot": "codex", "path": "a.rs", "line": 3 }, { "author": "ann" }],
        } }));
        let row = row("me/app#1");
        let got = card((&row, State::Failed), Some(&entry), true, |_| None);
        assert_eq!((got.name.as_str(), got.title.as_str()), ("#1", "T"));
        assert_eq!(texts(&got.checks), ["1 Failed", "1 Waiting", "1 Ready"]);
        assert_eq!(got.checks[0].tip, "1 failed: lint");
        assert_eq!(texts(&got.merge), ["⏬ behind Waiting", "💬 1 Failed"]);
        assert_eq!(
            texts(&got.bots),
            [
                "codex ✗ 1 Failed",
                "claude ✓ 1/2 Ready",
                "x ⏸ Off",
                "y ✓ Ready",
                "z new Off"
            ]
        );
    }

    #[test]
    fn an_ended_or_ready_one_says_only_that() {
        let merge = |state, value| {
            let entry = entry(json!({ "ready": value }));
            texts(&card((&row("me/app#1"), state), Some(&entry), true, |_| None).merge)
        };
        assert_eq!(
            merge(State::Ready, json!({ "ready": true })),
            ["✓ ready Ready"]
        );
        let failed = json!([{ "name": "c", "state": "failure" }]);
        let merged = json!({ "closed": true, "merged": true, "checks": failed });
        assert_eq!(merge(State::Merged, merged), ["merged Off"]);
        assert_eq!(
            merge(State::Closed, json!({ "closed": true })),
            ["closed Off"]
        );
        assert_eq!(
            merge(State::Failed, json!({ "conflict": true })),
            ["💥 conflict Failed"]
        );
        // One of another repository names it.
        let foreign = card((&row("me/lib#2"), State::Loading), None, false, |_| None);
        assert_eq!(foreign.name, "me/lib#2");
    }
}
