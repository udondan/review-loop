//! Reads pull requests, at most four at once. It runs nothing itself: it says
//! what to ask, and is told the answers.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::de::DeserializeOwned;

use super::ask::{Ask, Output, Part, limit_of};
use super::cache::Cache;
use super::state::Entries;
use super::window::Row;

const AT_ONCE: usize = 4;
/// How old, in seconds, what is read from GitHub again may be.
pub(super) const FRESH_S: u64 = 120;
/// Ten years: takes whatever rlp keeps.
pub(super) const ANY_S: u64 = 315_360_000;
/// How long to wait at least at a rate limit.
const LIMIT_MS: i64 = 60_000;
/// A readiness this young counts for the details read after it.
const JUST_MS: i64 = 30_000;

pub fn now_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

/// How much to read of a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    /// Its readiness, which the card shows.
    Card,
    /// The report and the bots, and the readiness too unless it is young.
    Details,
    All,
}

/// A read that waits or runs.
#[derive(Debug, Clone)]
struct Job {
    cwd: Vec<PathBuf>,
    depth: Depth,
    max_age: u64,
    /// How many commands of it run.
    left: usize,
}

#[derive(Debug)]
pub struct Reader {
    pub entries: Entries,
    /// The commands to run now.
    pub asks: Vec<Ask>,
    cache: Cache,
    waiting: Vec<(String, Job)>,
    running: HashMap<String, Job>,
    stamps: HashMap<PathBuf, Option<SystemTime>>,
    /// When to read again, in ms.
    limited: i64,
}

fn stamp_of(file: &PathBuf) -> Option<SystemTime> {
    fs::metadata(file).and_then(|m| m.modified()).ok()
}

impl Reader {
    pub fn new(cache: Cache) -> Self {
        Self {
            entries: Entries::new(),
            asks: Vec::new(),
            cache,
            waiting: Vec::new(),
            running: HashMap::new(),
            stamps: HashMap::new(),
            limited: 0,
        }
    }

    /// Why nothing is read right now, if so.
    pub fn paused(&self) -> Option<String> {
        let at = Timestamp::from_millisecond(self.limited).ok()?;
        (now_ms() < self.limited).then(|| {
            let at = at
                .to_zoned_datetime(TimeZone::system())
                .strftime("%H:%M:%S");
            format!("GitHub API limit reached, reading again at {at}")
        })
    }

    /// Asks for a read; one that waits already takes the wish on, also at a
    /// rate limit.
    pub(super) fn want(&mut self, row: &Row, depth: Depth, max_age: u64) {
        let job = Job {
            cwd: row.cwd.clone(),
            depth,
            max_age,
            left: 0,
        };
        match self.waiting.iter_mut().find(|(pr, _)| *pr == row.pr) {
            Some((_, old)) => {
                *old = Job {
                    depth: if depth == old.depth {
                        depth
                    } else {
                        Depth::All
                    },
                    max_age: max_age.min(old.max_age),
                    ..job
                };
            }
            None => self.waiting.push((row.pr.clone(), job)),
        }
        self.pump();
    }

    /// Starts the reads that wait; at a rate limit, they wait for its reset.
    pub fn pump(&mut self) {
        while now_ms() >= self.limited && self.running.len() < AT_ONCE {
            let is_free = |(pr, _): &(String, Job)| !self.running.contains_key(pr);
            let Some(at) = self.waiting.iter().position(is_free) else {
                return;
            };
            let (pr, job) = self.waiting.remove(at);
            let known = self.entries.get(&pr);
            let just = known.is_some_and(|e| e.ready.is_some() && now_ms() - e.checked < JUST_MS);
            // Right after a readiness, the details alone are missing.
            let parts: &[Part] = if job.depth == Depth::Details && just {
                &[Part::Report, Part::Bots]
            } else {
                &[Part::Ready]
            };
            self.start(&pr, job, parts);
        }
    }

    /// Asks for parts of a pull request.
    fn start(&mut self, pr: &str, job: Job, parts: &[Part]) {
        self.asks.extend(parts.iter().map(|&part| Ask {
            pr: pr.to_owned(),
            part,
            max_age: job.max_age,
            cwd: job.cwd.clone(),
        }));
        let left = parts.len();
        self.running.insert(pr.to_owned(), Job { left, ..job });
    }

    /// The JSON a command printed, or why there is none; None at a rate
    /// limit, where what was known stays.
    fn parsed<T: DeserializeOwned>(
        &mut self,
        ask: &Ask,
        got: &Output,
    ) -> Option<Result<T, String>> {
        let is_ok = got.code == Some(0) || (ask.part == Part::Ready && got.code == Some(1));
        if is_ok && let Ok(value) = serde_json::from_str(&got.stdout) {
            return Some(Ok(value));
        }
        let error = got.error();
        if let Some(limit) = limit_of(&error) {
            self.limited = limit.max(now_ms() + LIMIT_MS);
            return None;
        }
        Some(Err(error))
    }

    /// Takes what a command came to.
    pub fn got(&mut self, ask: &Ask, got: &Output) {
        let more = match ask.part {
            Part::Ready => {
                let ready = self.parsed(ask, got);
                let Some(ready) = ready else {
                    return self.done(&ask.pr);
                };
                let now = now_ms();
                let entry = self.entries.entry(ask.pr.clone()).or_default();
                let was_merged = entry.is_merged();
                (entry.ready, entry.error) = split(ready);
                if entry.is_merged() && !was_merged {
                    // They are from before, and would stay for good.
                    (entry.report, entry.list) = (None, None);
                }
                entry.checked = now;
                entry.old = false;
                if ask.max_age <= FRESH_S {
                    entry.fresh = now;
                }
                if entry.ready.is_none() {
                    return self.done(&ask.pr);
                }
                let job = self.running.get(&ask.pr);
                job.filter(|job| job.depth != Depth::Card).cloned()
            }
            Part::Report => {
                if let Some(report) = self.parsed(ask, got) {
                    let entry = self.entries.entry(ask.pr.clone()).or_default();
                    let (report, error) = split(report);
                    entry.report = report.or(entry.report.take());
                    entry.report_error = error;
                }
                None
            }
            Part::Bots => {
                if let Some(list) = self.parsed(ask, got) {
                    let entry = self.entries.entry(ask.pr.clone()).or_default();
                    let (list, error) = split(list);
                    entry.list = list.or(entry.list.take());
                    entry.list_error = error;
                }
                None
            }
        };
        if let Some(job) = more {
            return self.start(&ask.pr, job, &[Part::Report, Part::Bots]);
        }
        let left = self.running.get_mut(&ask.pr).map_or(0, |job| {
            job.left -= 1;
            job.left
        });
        if left == 0 {
            self.keep_read(&ask.pr);
            self.done(&ask.pr);
        }
    }

    fn keep_read(&mut self, pr: &str) {
        let stamp = self.entries.get(pr).and_then(|entry| {
            // Where it can't be written, the next start reads it anew.
            let _ = self.cache.put(pr, entry);
            entry.ready.as_ref()?.stamp.clone()
        });
        // The reads moved the stamp themselves: that is no change to read again.
        if let Some(file) = stamp {
            let time = stamp_of(&file);
            self.stamps.insert(file, time);
        }
    }

    fn done(&mut self, pr: &str) {
        self.running.remove(pr);
        self.pump();
    }

    /// Whether nothing is left to read.
    pub fn is_idle(&self) -> bool {
        self.running.is_empty()
    }

    /// Whether a pull request is read right now.
    pub(super) fn is_running(&self, pr: &str) -> bool {
        self.running.contains_key(pr)
    }

    /// Whether it is, or waits for it.
    pub(super) fn is_busy(&self, pr: &str) -> bool {
        self.is_running(pr) || self.waiting.iter().any(|(other, _)| other == pr)
    }

    /// Takes what an earlier start kept of a pull request.
    pub(super) fn recall(&mut self, pr: &str) {
        if let Some(entry) = self.cache.get(pr) {
            self.entries.insert(pr.to_owned(), entry);
        }
    }

    /// Whether the stamp file of a pull request changed since the last look.
    pub(super) fn is_changed(&mut self, file: PathBuf) -> bool {
        let time = stamp_of(&file);
        self.stamps.insert(file, time) != Some(time)
    }
}

fn split<T>(result: Result<T, String>) -> (Option<T>, Option<String>) {
    match result {
        Ok(value) => (Some(value), None),
        Err(error) => (None, Some(error)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::state::tests::entry;
    use super::*;

    fn rows(numbers: impl IntoIterator<Item = u32>) -> Vec<Row> {
        let row = |n| Row {
            pr: format!("a/b#{n}"),
            cwd: vec!["/".into()],
            ..Row::default()
        };
        numbers.into_iter().map(row).collect()
    }

    fn reader() -> (tempfile::TempDir, Reader) {
        let dir = tempfile::tempdir().unwrap();
        let reader = Reader::new(Cache::new(dir.path().join("pulls")));
        (dir, reader)
    }

    fn output(code: i32, value: &Value) -> Output {
        Output {
            code: Some(code),
            stdout: value.to_string(),
            stderr: String::new(),
        }
    }

    fn failed(error: &str) -> Output {
        Output {
            code: Some(2),
            stdout: String::new(),
            stderr: format!("rlp: warning: w\n{error}\n"),
        }
    }

    fn limit() -> Output {
        let at = Timestamp::from_millisecond(now_ms() + 1_000_000).unwrap();
        failed(&format!("rlp: GitHub says no; the limit resets at {at}"))
    }

    /// Answers all that is asked, also what is asked meanwhile.
    fn answer(reader: &mut Reader, answer: impl Fn(&Ask) -> Output) -> Vec<Ask> {
        let mut all = Vec::new();
        while !reader.asks.is_empty() {
            let asks = std::mem::take(&mut reader.asks);
            for ask in &asks {
                reader.got(ask, &answer(ask));
            }
            all.extend(asks);
        }
        all
    }

    #[test]
    fn reads_four_at_once_and_each_once() {
        let (_dir, mut reader) = reader();
        reader.take(&rows([1, 2, 3, 4, 5, 6]));
        reader.take(&rows([1, 2, 3, 4, 5, 6]));
        assert_eq!(reader.asks.len(), 4);
        let asks = answer(&mut reader, |_| output(1, &json!({})));
        assert_eq!(asks.len(), 6);
        assert!(reader.is_idle());
        assert_eq!(
            asks[0].args().join(" "),
            "--json ready a/b#1 --max-age 315360000"
        );
    }

    #[test]
    fn at_a_rate_limit_waits_for_the_reset_and_keeps_what_was_known() {
        let (_dir, mut reader) = reader();
        let all = rows(1..=6);
        reader.take(&all);
        let asks = answer(&mut reader, |ask| match ask.pr.as_str() {
            "a/b#1" => output(0, &json!({ "title": "T" })),
            _ => limit(),
        });
        // The first answer let one more start.
        assert_eq!(asks.len(), 5);
        assert!(reader.paused().unwrap().contains("reading again at"));
        reader.read_all(&all[..1]);
        reader.pump();
        assert!(reader.asks.is_empty() && reader.entries["a/b#1"].ready.is_some());

        // The one that waited, and the wish made meanwhile.
        reader.limited = now_ms() - 1;
        reader.pump();
        assert_eq!(answer(&mut reader, |_| output(0, &json!({}))).len(), 4);
        assert_eq!(reader.paused(), None);

        // Also of the details, what was known stays.
        reader.read_all(&all[..1]);
        answer(&mut reader, |ask| match ask.part {
            Part::Ready => output(1, &json!({})),
            _ => limit(),
        });
        assert!(reader.is_idle());
        assert_eq!(reader.entries["a/b#1"].report_error, None);
    }

    #[test]
    fn a_failure_shows_and_keeps_the_details_read_before() {
        let (_dir, mut reader) = reader();
        let all = rows([1]);
        reader.take(&all);
        answer(&mut reader, |_| output(1, &json!({})));
        reader.read_details(&all);
        // Right after the readiness, the details alone are missing.
        let asks = answer(&mut reader, |_| output(0, &json!({})));
        let parts: Vec<_> = asks.iter().map(|a| a.part).collect();
        assert_eq!(parts, [Part::Report, Part::Bots]);
        reader.read_details(&all);
        assert!(reader.asks.is_empty());

        reader.read_again(&all);
        answer(&mut reader, |ask| match ask.part {
            Part::Ready => output(1, &json!({})),
            _ => failed("rlp: boom"),
        });
        let entry = &reader.entries["a/b#1"];
        assert_eq!(entry.report_error.as_deref(), Some("rlp: boom"));
        assert_eq!(entry.list_error.as_deref(), Some("rlp: boom"));
        assert!(entry.report.is_some() && entry.list.is_some());

        reader.read_again(&all);
        answer(&mut reader, |_| Output::default());
        let entry = &reader.entries["a/b#1"];
        assert_eq!(entry.error.as_deref(), Some("rlp did not run"));
        assert_eq!(entry.ready, None);
    }

    #[test]
    fn a_merge_since_the_last_start_reads_the_details_anew() {
        let (dir, mut reader) = reader();
        let all = rows([1]);
        reader.read_all(&all);
        answer(&mut reader, |_| output(0, &json!({})));
        let mut again = Reader::new(Cache::new(dir.path().join("pulls")));
        again.take(&all);
        answer(&mut again, |_| {
            output(1, &json!({ "closed": true, "merged": true }))
        });
        assert_eq!(again.entries["a/b#1"].report, None);
        again.read_details(&all);
        assert_eq!(answer(&mut again, |_| output(0, &json!({}))).len(), 2);
        assert!(again.entries["a/b#1"].is_final());
    }

    #[test]
    fn a_wish_joins_the_one_that_waits() {
        let (_dir, mut reader) = reader();
        reader.take(&rows(1..=5));
        reader.read_all(&rows([5]));
        reader.read_all(&rows([5]));
        reader.take(&rows([2, 3, 4, 5]));
        let asks = answer(&mut reader, |_| output(0, &json!({})));
        let last: Vec<_> = asks.iter().filter(|a| a.pr == "a/b#5").collect();
        assert_eq!(last.len(), 3);
        assert!(last.iter().all(|a| a.max_age == 0));
    }

    #[test]
    fn reads_what_is_old_again_unless_nothing_changes_any_more() {
        let (_dir, mut reader) = reader();
        let now = 1_800_000_000_000;
        let parts = |ready: Value| entry(json!({ "ready": ready, "report": {}, "list": {} }));
        let pending = json!([{ "name": "c", "state": "pending" }]);
        reader.entries = [
            (1, parts(json!({}))),
            (2, parts(json!({ "closed": true }))),
            (
                3,
                parts(json!({ "closed": true, "merged": true, "checks": pending })),
            ),
            (4, parts(json!({ "closed": true, "merged": true }))),
            (5, parts(json!({}))),
        ]
        .map(|(n, entry)| (format!("a/b#{n}"), entry))
        .into();
        reader.entries.get_mut("a/b#5").unwrap().fresh = now - 1_000;
        reader.read_old(&rows(1..=6), now);
        let prs: Vec<_> = reader.asks.iter().map(|a| a.pr.as_str()).collect();
        assert_eq!(prs, ["a/b#1", "a/b#2", "a/b#3"]);
        assert_eq!(reader.asks[0].max_age, FRESH_S);
    }

    #[test]
    fn its_own_reads_are_no_change_and_the_next_start_recalls_them() {
        let (dir, mut reader) = reader();
        let stamp = dir.path().join("stamp");
        fs::write(&stamp, "1").unwrap();
        let all = rows([1]);
        let ready = json!({ "closed": true, "stamp": stamp });
        reader.take(&all);
        answer(&mut reader, |_| output(1, &ready));
        reader.read_changed(&all);
        assert!(reader.asks.is_empty());
        fs::remove_file(&stamp).unwrap();
        reader.read_changed(&all);
        assert_eq!(reader.asks.len(), 1);
        // While it is read, nobody looks.
        reader.read_changed(&all);
        answer(&mut reader, |_| {
            output(0, &json!({ "closed": true, "merged": true }))
        });
        reader.read_changed(&all);
        assert!(reader.asks.is_empty());

        let mut again = Reader::new(Cache::new(dir.path().join("pulls")));
        again.take(&all);
        // Nothing of it changes any more.
        again.read_again(&all);
        assert!(again.asks.is_empty() && !again.entries["a/b#1"].old);
    }
}
