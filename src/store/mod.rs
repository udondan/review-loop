//! The record of answered findings: one JSON Lines file per pull request,
//! only ever appended to.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use directories::ProjectDirs;
use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::pr_ref::PrRef;

/// The version of the entry format this build writes and reads.
pub const VERSION: u32 = 1;

/// How often [`Store::sweep`] looks for old files.
const SWEEP_EVERY: Duration = Duration::from_hours(24);

/// One answered finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The format version, [`VERSION`].
    pub v: u32,
    /// The finding: the ID of its comment, with `.<n>` for the n-th finding
    /// of a comment that holds several.
    pub id: String,
    pub source: Source,
    pub kind: Kind,
    /// The name of the bot adapter, if the author is a known bot.
    pub bot: Option<String>,
    pub author: String,
    pub url: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    /// The commit the finding was raised on.
    pub commit: Option<String>,
    /// The text of the finding.
    pub finding: String,
    pub reason: Option<String>,
    pub fixed_sha: Option<String>,
    /// The finding this one repeats.
    pub same_as: Option<String>,
    /// The rule the finding was answered by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    pub at: Timestamp,
}

/// Where a finding was posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Thread,
    IssueComment,
    ReviewBody,
}

/// What happened to a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Rejected,
    Fixed,
}

/// The directory of the store when the configuration sets none: the
/// platform's state directory, or its local data directory.
pub fn default_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("", "", "review-loop").context("can't find the home directory")?;
    Ok(dirs
        .state_dir()
        .unwrap_or(dirs.data_local_dir())
        .to_path_buf())
}

/// The lock on the entries of one pull request, held until it is dropped.
#[derive(Debug)]
pub struct Lock {
    _file: fs::File,
}

/// The store in one directory.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The file that holds the entries of `pr`.
    pub fn path(&self, pr: &PrRef) -> PathBuf {
        self.dir
            .join("github")
            .join(format!("{}.jsonl", pr.store_key()))
    }

    /// The entries of `pr`, oldest first. No file means no entries. An
    /// entry that corrects an earlier one of the same finding takes its
    /// place.
    pub fn load(&self, pr: &PrRef) -> Result<Vec<Entry>> {
        let path = self.path(pr);
        let text = match fs::read_to_string(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.with_context(|| format!("can't read {}", path.display()))?,
        };
        let mut entries: Vec<Entry> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let entry = parse(line).with_context(|| format!("{}:{}", path.display(), i + 1))?;
            match entries.iter_mut().find(|e| e.id == entry.id) {
                Some(earlier) => *earlier = entry,
                None => entries.push(entry),
            }
        }
        Ok(entries)
    }

    /// Locks the entries of `pr`, waiting while another command holds them:
    /// a finding is answered under the lock, so two commands never answer it
    /// both. The system frees the lock of a command that ends, so a crash
    /// leaves none behind.
    pub async fn lock(&self, pr: &PrRef) -> Result<Lock> {
        let path = self.path(pr).with_extension("lock");
        let context = || format!("can't lock {}", path.display());
        fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).with_context(context)?;
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .with_context(context)?;
        // Not a blocking wait: another task of this process may hold it.
        loop {
            match file.try_lock() {
                Err(fs::TryLockError::WouldBlock) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                locked => return locked.map(|()| Lock { _file: file }).with_context(context),
            }
        }
    }

    /// Appends `entry` to the entries of `pr`.
    pub fn append(&self, pr: &PrRef, entry: &Entry) -> Result<()> {
        let path = self.path(pr);
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
            let mut line = serde_json::to_string(entry)?;
            line.push('\n');
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)?
                .write_all(line.as_bytes())
        };
        write().with_context(|| format!("can't write {}", path.display()))
    }
}

/// A value saved for a pull request, with when it was saved.
#[derive(Debug, Serialize, Deserialize)]
struct Saved<T> {
    v: u32,
    at: Timestamp,
    value: T,
}

/// A session of a coding agent.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Session {
    /// The agent, such as `claude`.
    pub agent: String,
    /// The ID the agent gave it.
    pub id: String,
}

/// That a command worked on a pull request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Use {
    /// The pull request, as owner/repo#123.
    pub pr: String,
    /// The directory the command ran in.
    pub directory: PathBuf,
    /// The agent session that ran it, if one did.
    pub session: Option<Session>,
    /// When it last did.
    pub at: Timestamp,
}

/// An answer of the REST API, with the `ETag` to ask whether it changed.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub url: String,
    /// The media type asked for.
    pub accept: String,
    pub etag: String,
    pub body: String,
}

impl Store {
    /// The file that holds the answer to a GET of `url` as `accept`.
    fn answer_path(&self, url: &str, accept: &str) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        (url, accept).hash(&mut hasher);
        self.dir
            .join("github")
            .join(format!("etag-{:016x}.http", hasher.finish()))
    }

    /// The kept answer to a GET of `url` as `accept`. A file that can't be
    /// read, or that holds another answer, counts as none.
    pub fn answer(&self, url: &str, accept: &str) -> Option<Answer> {
        let text = fs::read(self.answer_path(url, accept)).ok()?;
        let answer: Answer = serde_json::from_slice(&text).ok()?;
        (answer.url == url && answer.accept == accept).then_some(answer)
    }

    /// Keeps `answer` in place of the one before. Moves no stamp: what is
    /// known about a pull request only changes with [`Store::save`].
    pub fn keep_answer(&self, answer: &Answer) -> Result<()> {
        let path = self.answer_path(&answer.url, &answer.accept);
        replace(&path, answer).with_context(|| format!("can't write {}", path.display()))
    }

    /// Notes that the kept answer to a GET of `url` as `accept` was of use,
    /// so [`Store::sweep`] leaves it. Where that fails, it is read in full
    /// some day.
    pub fn used_answer(&self, url: &str, accept: &str) {
        let file = OpenOptions::new()
            .write(true)
            .open(self.answer_path(url, accept));
        let _ = file.and_then(|file| file.set_modified(SystemTime::now()));
    }

    /// Notes that a command works on `pr` in `directory`, run by `session`.
    /// Each directory and session has a file of its own, so commands that
    /// run at once don't lose each other's. Moves no stamp.
    pub fn note_use(&self, pr: &PrRef, directory: &Path, session: Option<&Session>) -> Result<()> {
        let mut hasher = DefaultHasher::new();
        (directory, session).hash(&mut hasher);
        let name = format!("{}.{:016x}.used", pr.store_key(), hasher.finish());
        let path = self.dir.join("github").join(name);
        let used = Use {
            pr: pr.to_string(),
            directory: directory.to_owned(),
            session: session.cloned(),
            at: Timestamp::now(),
        };
        replace(&path, &used).with_context(|| format!("can't write {}", path.display()))
    }

    /// The pull requests commands worked on, each with the directory and
    /// session, the latest first. A file that can't be read is left out.
    pub fn uses(&self) -> Vec<Use> {
        let mut uses: Vec<Use> = fs::read_dir(self.dir.join("github"))
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "used"))
            .filter_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
            .collect();
        uses.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.pr.cmp(&b.pr)));
        uses
    }

    /// The directory for the overview in cmux.
    pub fn cmux(&self) -> PathBuf {
        self.dir.join("cmux")
    }

    /// The directory for what `rlp overview` read of each pull request.
    pub fn overview(&self) -> PathBuf {
        self.dir.join("overview")
    }

    /// The file that holds the value `name` of `pr`.
    fn saved_path(&self, pr: &PrRef, name: &str) -> PathBuf {
        self.dir
            .join("github")
            .join(format!("{}.{name}.json", pr.store_key()))
    }

    /// The file that changes whenever a value of `pr` is saved or removed,
    /// so a reader such as a status line can tell by its modification time
    /// that what it shows may be out of date.
    pub fn stamp(&self, pr: &PrRef) -> PathBuf {
        self.dir
            .join("github")
            .join(format!("{}.stamp", pr.store_key()))
    }

    fn touch(&self, pr: &PrRef) -> std::io::Result<()> {
        fs::write(self.stamp(pr), Timestamp::now().to_string())
    }

    /// Saves `value` as `name` of `pr`, in place of the one before.
    pub fn save<T: Serialize>(&self, pr: &PrRef, name: &str, value: &T) -> Result<()> {
        let path = self.saved_path(pr, name);
        let saved = Saved {
            v: VERSION,
            at: Timestamp::now(),
            value,
        };
        replace(&path, &saved)
            .and_then(|()| self.touch(pr))
            .with_context(|| format!("can't write {}", path.display()))
    }

    /// Removes the value `name` of `pr`, if there is one.
    pub fn forget(&self, pr: &PrRef, name: &str) -> Result<()> {
        let path = self.saved_path(pr, name);
        match fs::remove_file(&path).and_then(|()| self.touch(pr)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                Err(err).with_context(|| format!("can't remove {}", path.display()))
            }
            _ => Ok(()),
        }
    }

    /// The value `name` of `pr`, if one was saved within `max_age`. A file
    /// that can't be read counts as none: the value is read anew.
    pub fn saved<T: DeserializeOwned>(
        &self,
        pr: &PrRef,
        name: &str,
        max_age: Duration,
    ) -> Option<T> {
        let text = fs::read(self.saved_path(pr, name)).ok()?;
        let saved: Saved<T> = serde_json::from_slice(&text).ok()?;
        let age = Timestamp::now().duration_since(saved.at);
        let max_age = jiff::SignedDuration::try_from(max_age).ok()?;
        (saved.v == VERSION && age <= max_age).then_some(saved.value)
    }

    /// The names of the values saved for `pr`, sorted.
    pub fn names(&self, pr: &PrRef) -> Vec<String> {
        let prefix = format!("{}.", pr.store_key());
        let mut names: Vec<String> = fs::read_dir(self.dir.join("github"))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter_map(|file| {
                Some(
                    file.strip_prefix(&prefix)?
                        .strip_suffix(".json")?
                        .to_owned(),
                )
            })
            .collect();
        names.sort();
        names
    }

    /// Removes what is kept in the store and was not written for
    /// `max_age`: the values of pull requests no command reads any more; and
    /// the answers of GitHub that were of no use for `answer_age`.
    /// The entries stay, since later findings are compared with them, and so
    /// do the locks: a lock file removed while a command opens it would let
    /// two commands hold the lock. Looks at most once a day; returns how
    /// many files it removed.
    pub fn sweep(&self, max_age: Duration, answer_age: Duration) -> usize {
        let dir = self.dir.join("github");
        let marker = dir.join(".swept");
        let age = |path: &Path| {
            fs::metadata(path)
                .and_then(|m| m.modified())
                .ok()?
                .elapsed()
                .ok()
        };
        if age(&marker).is_some_and(|age| age < SWEEP_EVERY) || fs::write(&marker, "").is_err() {
            return 0;
        }
        let old = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                let max_age = match path.extension().and_then(|e| e.to_str()) {
                    None | Some("jsonl" | "lock") => return false,
                    Some("http") => answer_age,
                    Some(_) => max_age,
                };
                age(path).is_some_and(|age| age > max_age)
            });
        old.filter(|path| fs::remove_file(path).is_ok()).count()
    }
}

/// Writes `value` to `path`. Readers never see half a file: it is written
/// beside and then moved. On Unix only the user can read it, since it may come
/// from a private repository.
pub(crate) fn replace<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let part = path.with_extension(format!("{}.part", std::process::id()));
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&part)?
        .write_all(&serde_json::to_vec(value)?)?;
    fs::rename(&part, path)
}

fn parse(line: &str) -> Result<Entry> {
    let value: serde_json::Value = serde_json::from_str(line)?;
    let version = value.get("v").and_then(serde_json::Value::as_u64);
    if version.is_some_and(|v| v > u64::from(VERSION)) {
        bail!(
            "written by a newer version of rlp (format {})",
            version.unwrap_or_default()
        );
    }
    Ok(serde_json::from_value(value)?)
}

/// The latest entry of the finding `id`.
pub fn find<'a>(entries: &'a [Entry], id: &str) -> Option<&'a Entry> {
    entries.iter().rev().find(|e| e.id == id)
}

/// The first finding that `entry` repeats, following `same_as` through the
/// rejections. `None` if the chain is broken or runs in a circle.
pub fn root<'a>(entries: &'a [Entry], entry: &'a Entry) -> Option<&'a Entry> {
    let mut seen = HashSet::new();
    let mut current = entry;
    while let Some(next) = &current.same_as {
        if !seen.insert(current.id.as_str()) {
            return None;
        }
        current = entries
            .iter()
            .rev()
            .find(|e| e.id == *next && e.kind == Kind::Rejected)?;
    }
    Some(current)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn pr() -> PrRef {
        "octo/repo#7".parse().unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_what_came_from_github() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let answer = Answer {
            url: "https://api.github.com/x".into(),
            accept: "application/json".into(),
            etag: "\"1\"".into(),
            body: "{}".into(),
        };
        let value = store.saved_path(&pr(), "ready");
        // A file of an earlier version, which others could read.
        fs::create_dir_all(value.parent().unwrap()).unwrap();
        fs::write(&value, "{}").unwrap();
        fs::set_permissions(&value, fs::Permissions::from_mode(0o644)).unwrap();

        store.save(&pr(), "ready", &1_u32).unwrap();
        store.keep_answer(&answer).unwrap();
        for path in [value, store.answer_path(&answer.url, &answer.accept)] {
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{}", path.display());
        }
    }

    #[test]
    fn keeps_the_latest_saved_value_for_its_time() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let hour = Duration::from_hours(1);
        assert_eq!(store.saved::<u32>(&pr(), "ready", hour), None);
        store.save(&pr(), "ready", &1_u32).unwrap();
        store.save(&pr(), "ready", &2_u32).unwrap();
        assert_eq!(store.saved::<u32>(&pr(), "ready", hour), Some(2));

        // Too old, of another format, or not readable: none.
        let file = dir.path().join("github/octo__repo__7.ready.json");
        let at = (Timestamp::now() - jiff::SignedDuration::from_hours(2)).to_string();
        fs::write(&file, format!(r#"{{"v":1,"at":"{at}","value":3}}"#)).unwrap();
        assert_eq!(store.saved::<u32>(&pr(), "ready", hour), None);
        assert_eq!(
            store.saved::<u32>(&pr(), "ready", Duration::from_hours(3)),
            Some(3)
        );
        assert_eq!(store.saved::<u32>(&pr(), "ready", Duration::MAX), None);
        let now = Timestamp::now();
        fs::write(&file, format!(r#"{{"v":2,"at":"{now}","value":3}}"#)).unwrap();
        assert_eq!(store.saved::<u32>(&pr(), "ready", hour), None);
        fs::write(&file, "{").unwrap();
        assert_eq!(store.saved::<u32>(&pr(), "ready", hour), None);

        // A file where the directory belongs can't be written to.
        let blocked = Store::new(dir.path().join("file"));
        fs::write(dir.path().join("file"), "").unwrap();
        let err = blocked.save(&pr(), "ready", &1_u32).unwrap_err();
        assert!(err.to_string().starts_with("can't write"), "{err}");

        // Forgotten, it is none; forgetting none is fine. Each save and each
        // removal moves the stamp on.
        let stamp = dir.path().join("github/octo__repo__7.stamp");
        assert_eq!(store.stamp(&pr()), stamp);
        let saved = fs::read_to_string(&stamp).unwrap();
        store.forget(&pr(), "ready").unwrap();
        assert_ne!(fs::read_to_string(&stamp).unwrap(), saved);
        assert_eq!(store.saved::<u32>(&pr(), "ready", hour), None);
        store.forget(&pr(), "ready").unwrap();
        fs::create_dir_all(&file).unwrap();
        let err = store.forget(&pr(), "ready").unwrap_err();
        assert!(err.to_string().starts_with("can't remove"), "{err}");
    }

    #[test]
    fn keeps_answers_without_moving_a_stamp() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let answer = |etag: &str| Answer {
            url: "https://api.github.com/user".into(),
            accept: "json".into(),
            etag: etag.into(),
            body: "{}".into(),
        };
        let read = |accept: &str| store.answer("https://api.github.com/user", accept);
        assert_eq!(read("json"), None);
        store.keep_answer(&answer("1")).unwrap();
        store.keep_answer(&answer("2")).unwrap();
        assert_eq!(read("json"), Some(answer("2")));
        assert_eq!(read("raw"), None);
        // One file, and neither a stamp nor a value of a pull request.
        let github = dir.path().join("github");
        assert_eq!(fs::read_dir(&github).unwrap().count(), 1);
        assert_eq!(store.names(&pr()), Vec::<String>::new());

        // A file with the answer to something else, or a broken one: none.
        let file = store.answer_path("https://api.github.com/user", "json");
        let other = Answer {
            url: "https://api.github.com/other".into(),
            ..answer("3")
        };
        fs::write(&file, serde_json::to_vec(&other).unwrap()).unwrap();
        assert_eq!(read("json"), None);
        fs::write(&file, "{").unwrap();
        assert_eq!(read("json"), None);

        // Gone once it was of no use for long, before the values are.
        let days = |days: u64| Duration::from_hours(days * 24);
        let sweep = || {
            let _ = fs::remove_file(github.join(".swept"));
            store.sweep(days(30), days(3))
        };
        store.save(&pr(), "pull", &1_u32).unwrap();
        age(&github.join("octo__repo__7.pull.json"), 4);
        age(&file, 4);
        store.used_answer("https://api.github.com/user", "json");
        assert_eq!(sweep(), 0);
        age(&file, 4);
        assert_eq!(sweep(), 1);
        assert!(!file.exists());
        assert_eq!(store.names(&pr()), ["pull"]);
        // Without the file, there is nothing to note.
        store.used_answer("https://api.github.com/user", "json");
        assert!(!file.exists());

        let blocked = Store::new(dir.path().join("file"));
        fs::write(dir.path().join("file"), "").unwrap();
        let err = blocked.keep_answer(&answer("1")).unwrap_err();
        assert!(err.to_string().starts_with("can't write"), "{err}");
    }

    /// Sets the modification time of `path` to `days` days ago.
    fn age(path: &Path, days: u64) {
        let file = fs::File::options().write(true).open(path).unwrap();
        let then = SystemTime::now() - Duration::from_hours(days * 24);
        file.set_modified(then).unwrap();
    }

    #[test]
    fn keeps_who_worked_on_a_pull_request() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        assert_eq!(store.uses(), []);
        let session = Session {
            agent: "claude".into(),
            id: "1".into(),
        };
        let other: PrRef = "octo/repo#70".parse().unwrap();
        let note = |pr: &PrRef, dir: &str, session| {
            store.note_use(pr, Path::new(dir), session).unwrap();
        };
        note(&pr(), "/a", None);
        note(&pr(), "/a", Some(&session));
        note(&other, "/b", Some(&session));
        // The same again only takes the place of the one before.
        note(&pr(), "/a", None);
        let uses = store.uses();
        let found: Vec<_> = uses
            .iter()
            .map(|u| (u.pr.as_str(), u.session.is_some()))
            .collect();
        assert_eq!(uses.len(), 3);
        assert_eq!(found[0], ("octo/repo#7", false));
        assert_eq!(uses[0].directory, Path::new("/a"));
        // It is no value of the pull request and moves no stamp.
        assert_eq!(store.names(&pr()), Vec::<String>::new());
        assert!(!store.stamp(&pr()).exists());

        // A broken file is left out, and an old one goes.
        let github = dir.path().join("github");
        fs::write(github.join("octo__repo__9.0.used"), "{").unwrap();
        assert_eq!(store.uses().len(), 3);
        for file in fs::read_dir(&github).unwrap() {
            age(&file.unwrap().path(), 31);
        }
        let month = Duration::from_hours(30 * 24);
        assert_eq!(store.sweep(month, month), 4);
        assert_eq!(store.uses(), []);

        let blocked = Store::new(dir.path().join("file"));
        fs::write(dir.path().join("file"), "").unwrap();
        let err = blocked.note_use(&pr(), Path::new("/a"), None).unwrap_err();
        assert!(err.to_string().starts_with("can't write"), "{err}");
    }

    #[tokio::test]
    async fn sweeps_what_was_not_written_for_long() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let month = Duration::from_hours(30 * 24);
        // No directory yet: nothing to sweep.
        assert_eq!(store.sweep(month, month), 0);

        let other: PrRef = "octo/repo#70".parse().unwrap();
        store.save(&pr(), "pull", &1_u32).unwrap();
        store.save(&pr(), "behind-main-abc", &1_u32).unwrap();
        store.save(&other, "pull", &1_u32).unwrap();
        store.append(&pr(), &entry("a", None)).unwrap();
        assert_eq!(store.names(&pr()), ["behind-main-abc", "pull"]);
        drop(store.lock(&pr()).await.unwrap());
        // All of it new: nothing to sweep.
        assert_eq!(store.sweep(month, month), 0);

        let github = dir.path().join("github");
        for file in [
            "octo__repo__7.pull.json",
            "octo__repo__7.jsonl",
            "octo__repo__7.lock",
        ] {
            age(&github.join(file), 31);
        }
        for file in ["octo__repo__7.stamp", "octo__repo__70.pull.json"] {
            age(&github.join(file), 40);
        }
        age(&github.join("octo__repo__7.behind-main-abc.json"), 29);
        // Looked at within a day: not again.
        assert_eq!(store.sweep(month, month), 0);
        age(&github.join(".swept"), 2);
        // Old values and stamps go; entries and locks stay.
        assert_eq!(store.sweep(month, month), 3);
        assert_eq!(store.names(&pr()), ["behind-main-abc"]);
        assert_eq!(store.names(&other), Vec::<String>::new());
        assert!(github.join("octo__repo__7.jsonl").exists());
        assert!(github.join("octo__repo__7.lock").exists());

        // A store it can't write to is left as it is.
        let blocked = Store::new(dir.path().join("file"));
        fs::write(dir.path().join("file"), "").unwrap();
        assert_eq!(blocked.sweep(month, month), 0);
    }

    #[tokio::test]
    async fn one_command_at_a_time_holds_the_lock() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let held = store.lock(&pr()).await.unwrap();
        let wait = Duration::from_millis(200);
        assert!(tokio::time::timeout(wait, store.lock(&pr())).await.is_err());
        drop(held);
        tokio::time::timeout(wait, store.lock(&pr()))
            .await
            .unwrap()
            .unwrap();

        // A directory where the lock file belongs can't be locked.
        let blocked = Store::new(dir.path().join("file"));
        fs::write(dir.path().join("file"), "").unwrap();
        let err = blocked.lock(&pr()).await.unwrap_err();
        assert!(err.to_string().starts_with("can't lock"), "{err}");
    }

    pub(crate) fn entry(id: &str, same_as: Option<&str>) -> Entry {
        Entry {
            v: VERSION,
            id: id.into(),
            source: Source::Thread,
            kind: Kind::Rejected,
            bot: Some("codex".into()),
            author: "chatgpt-codex-connector[bot]".into(),
            url: format!("https://github.com/octo/repo/pull/7#discussion_r{id}"),
            path: Some("src/lib.rs".into()),
            line: Some(3),
            commit: Some("abc".into()),
            finding: "finding".into(),
            reason: Some("reason".into()),
            fixed_sha: None,
            same_as: same_as.map(Into::into),
            rule: None,
            at: "2026-12-11T12:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn appends_and_loads() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        assert_eq!(store.load(&pr()).unwrap(), Vec::<Entry>::new());
        let first = entry("1", None);
        let second = Entry {
            source: Source::IssueComment,
            kind: Kind::Fixed,
            fixed_sha: Some("def".into()),
            ..entry("2", None)
        };
        store.append(&pr(), &first).unwrap();
        store.append(&pr(), &second).unwrap();
        assert_eq!(
            store.path(&pr()),
            dir.path().join("github/octo__repo__7.jsonl")
        );
        assert_eq!(store.load(&pr()).unwrap(), vec![first, second]);
    }

    #[test]
    fn reports_bad_files() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let path = store.path(&pr());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let good = serde_json::to_string(&entry("1", None)).unwrap();
        for (text, message) in [
            (format!("{good}\n\nnot json\n"), "octo__repo__7.jsonl:3"),
            (
                r#"{"v":2,"id":"1"}"#.to_owned(),
                "newer version of rlp (format 2)",
            ),
            (r#"{"v":1,"id":"1"}"#.to_owned(), "missing field"),
        ] {
            fs::write(&path, text).unwrap();
            let err = format!("{:#}", store.load(&pr()).unwrap_err());
            assert!(err.contains(message), "{err}");
        }
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(format!("{:#}", store.load(&pr()).unwrap_err()).contains("can't read"));
        let err = store.append(&pr(), &entry("1", None)).unwrap_err();
        assert!(format!("{err:#}").contains("can't write"));
    }

    #[test]
    fn follows_repeats_to_the_root() {
        let entries = vec![
            entry("1", None),
            entry("2", Some("1")),
            entry("3", Some("2")),
            entry("4", Some("5")),
            entry("5", Some("4")),
            entry("6", Some("9")),
        ];
        assert_eq!(find(&entries, "3").unwrap().id, "3");
        assert!(find(&entries, "9").is_none());
        assert_eq!(root(&entries, &entries[2]).unwrap().id, "1");
        assert_eq!(root(&entries, &entries[0]).unwrap().id, "1");
        assert!(root(&entries, &entries[3]).is_none());
        assert!(root(&entries, &entries[5]).is_none());
    }

    #[test]
    fn a_later_fix_keeps_the_rejection_as_root() {
        let entries = vec![
            entry("1", None),
            entry("2", Some("1")),
            Entry {
                kind: Kind::Fixed,
                ..entry("1", None)
            },
        ];
        assert_eq!(root(&entries, &entries[1]).unwrap().kind, Kind::Rejected);
    }

    #[test]
    fn finds_the_latest_entry() {
        let entries = vec![
            entry("1", None),
            Entry {
                kind: Kind::Fixed,
                ..entry("1", None)
            },
        ];
        assert_eq!(find(&entries, "1").unwrap().kind, Kind::Fixed);
    }

    #[test]
    fn default_dir_is_named_after_the_tool() {
        assert!(
            default_dir()
                .unwrap()
                .to_string_lossy()
                .contains("review-loop")
        );
    }
}
