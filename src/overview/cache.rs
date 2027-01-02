//! What the overview keeps for its next start: of each pull request, in files
//! that all windows share, so it shows at once; and of a window, what the user
//! chose there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use serde::{Deserialize, Serialize};

use super::details::Tab;
use super::entry::Entry;
use super::state::State;
use super::window::OpenPull;
use crate::store::replace;

const KEEP: Duration = Duration::from_hours(30 * 24);
const VERSION: u32 = 1;

/// What was read of each pull request.
#[derive(Debug)]
pub struct Cache {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    v: u32,
    entry: Entry,
}

impl Cache {
    /// The cache in `dir`, cleared of what nobody read for 30 days.
    pub fn new(dir: PathBuf) -> Self {
        let cache = Self { dir };
        cache.sweep(SystemTime::now());
        cache
    }

    fn file(&self, pr: &str) -> PathBuf {
        let name = pr.to_lowercase().replace('/', "%2F").replace('#', "%23");
        self.dir.join(format!("{name}.json"))
    }

    /// What was kept of a pull request, marked as old unless it is final.
    pub fn get(&self, pr: &str) -> Option<Entry> {
        let kept: Kept = serde_json::from_slice(&fs::read(self.file(pr)).ok()?).ok()?;
        let old = !kept.entry.is_final();
        (kept.v == VERSION && kept.entry.ready.is_some()).then_some(Entry { old, ..kept.entry })
    }

    pub fn put(&self, pr: &str, entry: &Entry) -> io::Result<()> {
        let entry = Entry {
            error: None,
            report_error: None,
            list_error: None,
            ..entry.clone()
        };
        replace(&self.file(pr), &Kept { v: VERSION, entry })
    }

    fn sweep(&self, now: SystemTime) {
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        for file in files {
            let written = file.metadata().and_then(|m| m.modified());
            let age = written.ok().and_then(|at| now.duration_since(at).ok());
            if age.is_some_and(|age| age > KEEP) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

/// What a window keeps.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kind {
    tab: Option<Tab>,
    /// The open pull requests of each repository, as GitHub listed them last.
    open: BTreeMap<String, Vec<OpenPull>>,
    /// When each pull request was first seen ended, in ms. Its name is in
    /// lower case here, as worktrees and commands may spell it differently.
    ended: BTreeMap<String, i64>,
    /// The ended ones the user removed.
    removed: BTreeSet<String>,
}

/// The memory of a window, in `file` if it has one.
#[derive(Debug)]
pub struct Memory {
    file: Option<PathBuf>,
    kept: Kind,
}

/// How long ended pull requests stay, in ms: as many minutes as `setting`
/// says, or until they are removed.
fn keep_of(setting: &str) -> i64 {
    let minutes = setting.trim().parse::<u32>();
    minutes.map_or(i64::MAX, |minutes| i64::from(minutes) * 60_000)
}

impl Memory {
    pub fn new(file: Option<&Path>) -> Self {
        let text = file.and_then(|file| fs::read(file).ok());
        let kept = text.and_then(|text| serde_json::from_slice::<Kind>(&text).ok());
        let mut kept = kept.unwrap_or_default();
        // An earlier version of the extension for VS Code kept them as spelled.
        let ended = kept.ended.into_iter();
        kept.ended = ended.map(|(pr, at)| (pr.to_lowercase(), at)).collect();
        kept.removed = kept.removed.iter().map(|pr| pr.to_lowercase()).collect();
        Self {
            file: file.map(Path::to_owned),
            kept,
        }
    }

    /// Where it can't be written, the overview goes on without it.
    fn save(&self) {
        if let Some(file) = &self.file {
            let _ = replace(file, &self.kept);
        }
    }

    pub fn tab(&self) -> Option<Tab> {
        self.kept.tab
    }

    pub fn choose(&mut self, tab: Tab) {
        self.kept.tab = Some(tab);
        self.save();
    }

    /// The open pull requests of `repos`.
    pub fn open<'a>(&self, repos: impl IntoIterator<Item = &'a String>) -> Vec<OpenPull> {
        let lists = repos
            .into_iter()
            .filter_map(|repo| self.kept.open.get(repo));
        lists.flatten().cloned().collect()
    }

    /// Takes what GitHub listed; a look that failed keeps what was known.
    pub fn list(&mut self, lists: Vec<(String, Option<Vec<OpenPull>>)>) {
        for (repo, open) in lists {
            if let Some(open) = open {
                self.kept.open.insert(repo, open);
            }
        }
        self.save();
    }

    /// Whether a pull request shows, if merged and closed ones stay as long
    /// as `setting` says.
    pub fn shows(&self, pr: &str, state: State, setting: &str, now: i64) -> bool {
        let pr = pr.to_lowercase();
        let since = self.kept.ended.get(&pr).copied().unwrap_or(now);
        !state.is_ended() || (!self.kept.removed.contains(&pr) && now - since < keep_of(setting))
    }

    /// Notes which ended; one that is open again may end anew.
    pub fn note<'a>(&mut self, rows: impl IntoIterator<Item = (&'a String, State)>, now: i64) {
        let mut changed = false;
        for (pr, state) in rows {
            let pr = pr.to_lowercase();
            if state.is_ended() && !self.kept.ended.contains_key(&pr) {
                self.kept.ended.insert(pr.clone(), now);
                changed = true;
            }
            if matches!(state, State::Failed | State::Waiting | State::Ready) {
                changed |= self.kept.ended.remove(&pr).is_some();
                changed |= self.kept.removed.remove(&pr);
            }
        }
        if changed {
            self.save();
        }
    }

    pub fn remove(&mut self, pr: &str) {
        self.kept.removed.insert(pr.to_lowercase());
        self.save();
    }

    /// Shows one again that was removed.
    pub fn restore(&mut self, pr: &str) {
        if self.kept.removed.remove(&pr.to_lowercase()) {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::state::tests::entry;
    use super::*;

    #[test]
    fn keeps_a_pull_request_for_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().join("pulls"));
        assert_eq!(cache.get("a/b#1"), None);
        let open = entry(json!({ "ready": { "title": "T" }, "list_error": "boom" }));
        cache.put("a/b#1", &open).unwrap();
        let got = cache.get("A/b#1").unwrap();
        assert!(got.old && got.list_error.is_none());

        let merged =
            json!({ "ready": { "closed": true, "merged": true }, "report": {}, "list": {} });
        cache.put("a/b#1", &entry(merged)).unwrap();
        assert!(!cache.get("a/b#1").unwrap().old);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(cache.file("a/b#1"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(cache.file("a/b#1"), "{").unwrap();
        assert_eq!(cache.get("a/b#1"), None);
        cache.sweep(SystemTime::now());
        assert!(cache.file("a/b#1").exists());
        cache.sweep(SystemTime::now() + KEEP + KEEP);
        assert!(!cache.file("a/b#1").exists());
    }

    #[test]
    fn a_failed_look_keeps_the_pull_requests_known() {
        let (repo, mut memory) = ("a/b".to_owned(), Memory::new(None));
        let pull = OpenPull {
            pr: "a/b#1".into(),
            title: String::new(),
            branch: String::new(),
            head: String::new(),
            owner: String::new(),
        };
        memory.list(vec![(repo.clone(), Some(vec![pull.clone()]))]);
        memory.list(vec![(repo.clone(), None)]);
        assert_eq!(memory.open([&repo]), [pull]);
    }

    #[test]
    fn a_removed_one_stays_away_however_it_is_spelled() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("memory.json");
        let kept =
            json!({ "tab": "bots", "removed": ["Me/App#1"], "ended": { "Me/App#2": 1_000 } });
        fs::write(&file, kept.to_string()).unwrap();
        let memory = Memory::new(Some(&file));
        let shows = |pr| memory.shows(pr, State::Merged, "5", 301_000);
        assert!(!shows("me/app#1") && !shows("ME/app#1"));
        assert!(!shows("me/app#2") && shows("me/app#3"));
        assert_eq!(memory.tab(), Some(Tab::Bots));
    }

    #[test]
    fn ended_pull_requests_stay_as_long_as_set() {
        let pr = "a/b#1".to_owned();
        let mut memory = Memory::new(None);
        let shows = |memory: &Memory, setting, now| memory.shows(&pr, State::Merged, setting, now);
        memory.note([(&pr, State::Merged)], 1_000);
        memory.note([(&pr, State::Merged)], 2_000);
        assert!(shows(&memory, "manual", i64::MAX));
        assert!(shows(&memory, "5", 300_999) && !shows(&memory, "5", 301_000));
        assert!(!shows(&memory, "0", 1_000));
        memory.remove(&pr);
        assert!(!shows(&memory, "manual", 1_000));
        assert!(memory.shows(&pr, State::Ready, "0", 1_000));
        memory.restore("A/B#1");
        assert!(shows(&memory, "manual", 1_000));
        memory.remove(&pr);
        // Open again, it may end anew; while it loads, nobody can tell.
        memory.note([(&pr, State::Loading)], 3_000);
        assert!(!shows(&memory, "manual", 3_000));
        memory.note([(&pr, State::Ready)], 3_000);
        assert!(shows(&memory, "5", 400_000));
    }
}
