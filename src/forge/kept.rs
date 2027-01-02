//! Keeps what is read from the forge, so a later command can show it without
//! asking again.
//!
//! Every read of a pull request's state, threads, comments, reviews and
//! checks is kept in the store, part by part, each with the time it was read:
//! whichever command read it last, `watch` included. A command given a
//! maximum age takes each part from the store while it is that young, and
//! reads only the older parts anew. When a commit was made, and what it
//! changes against a commit of the base, don't change, so those parts are
//! taken at any age. The state of a pull request is never taken once it is
//! older than [`STATE_AGE`], whatever the maximum age: it tells of a merge or
//! a push, and to ask whether it changed costs next to nothing. What a command
//! computes from the parts,
//! such as whether the pull request is ready with the bots active now, is
//! always computed anew. A write to the pull request forgets the parts it
//! changes.

use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{
    BaseRules, Check, Comment, CommitStatus, Forge, Listener, MergeMessage, MergeMethod, Merged,
    OpenPull, Pull, Thread,
};
use crate::pr_ref::PrRef;
use crate::store::Store;

/// A forge whose reads are kept in a store.
#[derive(Debug)]
pub struct Kept<F> {
    inner: F,
    store: Store,
    /// How old a kept part may be to be shown; `None`: every part is read.
    max_age: Option<Duration>,
    /// The pull requests read so far: a write that names none, such as the
    /// resolving of a thread, forgets their parts.
    read: Mutex<Vec<PrRef>>,
}

/// A check with what its app says, which the output of a check leaves out.
#[derive(Serialize, Deserialize)]
struct KeptCheck {
    #[serde(flatten)]
    check: Check,
    report: Option<Comment>,
    running: Option<Comment>,
    #[serde(default)]
    annotations: u32,
}

impl From<Check> for KeptCheck {
    fn from(check: Check) -> Self {
        Self {
            report: check.report.clone(),
            running: check.running.clone(),
            annotations: check.annotations,
            check,
        }
    }
}

impl From<KeptCheck> for Check {
    fn from(kept: KeptCheck) -> Self {
        Self {
            report: kept.report,
            running: kept.running,
            annotations: kept.annotations,
            ..kept.check
        }
    }
}

/// The names of the parts, each in a file of its own.
const PULL: &str = "pull";
const THREADS: &str = "threads";
const COMMENTS: &str = "comments";
const REVIEWS: &str = "reviews";
const COMMIT_CHECKS: &str = "commit-checks";
const EARLIER_HEADS: &str = "earlier-heads";
/// The parts that a push makes outdated: the reviews of the new head come
/// with it, and threads and commits change.
const PUSHED: [&str; 5] = [THREADS, COMMENTS, REVIEWS, COMMIT_CHECKS, EARLIER_HEADS];
/// How long a part that no longer changes is kept: as good as for ever.
const LASTING: Duration = Duration::from_hours(100 * 365 * 24);

/// How old the kept state of a pull request may be at most.
const STATE_AGE: Duration = Duration::from_mins(5);
/// How old a kept file of the repository may be at most. To ask for one that
/// does not exist counts against the rate limit each time.
const FILE_AGE: Duration = Duration::from_hours(1);

fn checks_of(sha: &str) -> String {
    format!("checks-{sha}")
}

/// A branch name in a file name.
/// Whether `base` is the full SHA of a commit, not a branch.
fn is_commit(base: &str) -> bool {
    base.len() == 40 && base.bytes().all(|b| b.is_ascii_hexdigit())
}

fn branch(base: &str) -> String {
    base.replace('%', "%25").replace('/', "%2F")
}

impl<F: Forge> Kept<F> {
    /// Keeps the reads of `inner` in `store`, and shows none of them.
    pub fn new(inner: F, store: Store) -> Self {
        Self {
            inner,
            store,
            max_age: None,
            read: Mutex::new(Vec::new()),
        }
    }

    /// Shows the parts read at most `max_age` ago instead of reading them.
    #[must_use]
    pub fn max_age(self, max_age: Option<Duration>) -> Self {
        Self { max_age, ..self }
    }

    /// The part `name` of `pr`: kept, if young enough, otherwise read and
    /// kept.
    async fn part<T: Serialize + DeserializeOwned>(
        &self,
        pr: &PrRef,
        name: &str,
        read: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        self.kept(pr, name, self.max_age, read).await
    }

    /// The part `name` of `pr` that no longer changes once read, such as
    /// what a commit changes: kept at any age, with a max age at all.
    async fn lasting<T: Serialize + DeserializeOwned>(
        &self,
        pr: &PrRef,
        name: &str,
        read: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let max_age = self.max_age.map(|_| LASTING);
        self.kept(pr, name, max_age, read).await
    }

    /// The part `name` of `pr`, as [`Self::part`], but never older than
    /// `cap`.
    async fn capped<T: Serialize + DeserializeOwned>(
        &self,
        pr: &PrRef,
        name: &str,
        cap: Duration,
        read: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let max_age = self.max_age.map(|age| age.min(cap));
        self.kept(pr, name, max_age, read).await
    }

    async fn kept<T: Serialize + DeserializeOwned>(
        &self,
        pr: &PrRef,
        name: &str,
        max_age: Option<Duration>,
        read: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        if let Ok(mut read) = self.read.lock()
            && !read.contains(pr)
        {
            read.push(pr.clone());
        }
        if let Some(value) = max_age.and_then(|age| self.store.saved(pr, name, age)) {
            return Ok(value);
        }
        let value = read.await?;
        // A part that can't be kept is read anew next time.
        let _ = self.store.save(pr, name, &value);
        Ok(value)
    }

    /// Forgets the parts that `pull`, just read, makes useless. Once it was
    /// closed, merged or reopened since `before`, all but its state: they may
    /// lack what came last, and what is read from then on is kept again. Once
    /// it has another head, those that only matter for that head, and what the
    /// push may have changed.
    fn tidy(&self, pr: &PrRef, pull: &Pull, before: Option<&Pull>) {
        let forget = |outdated: &dyn Fn(&str) -> bool| {
            let names = self.store.names(pr);
            names
                .iter()
                .filter(|name| outdated(name))
                .for_each(|name| self.forget(pr, name));
        };
        // One closed when it was last read may have been reopened and merged
        // since. One without a kept state counts as open before: a merge by
        // rlp forgets it.
        let state = |pull: &Pull| (pull.open, pull.merged.is_some());
        if before.map_or((true, false), state) != state(pull) {
            forget(&|name| name != PULL);
        } else if let Some(before) = before.filter(|before| before.head != pull.head) {
            let suffix = format!("-{}", before.head);
            forget(&|name| {
                let head_bound = ["behind-", "changes-", "approvals-"]
                    .iter()
                    .any(|part| name.starts_with(part));
                head_bound && name.ends_with(&suffix) || PUSHED.contains(&name)
            });
        }
    }

    /// Forgets the part `name` of `pr`, once a write changed it. One that
    /// can't be removed ages out.
    fn forget(&self, pr: &PrRef, name: &str) {
        let _ = self.store.forget(pr, name);
    }

    /// Forgets the part `name` of every pull request read so far.
    fn forget_read(&self, name: &str) {
        let read = self.read.lock().map_or_default(|read| read.clone());
        for pr in &read {
            self.forget(pr, name);
        }
    }
}

impl<F: Forge> Forge for Kept<F> {
    async fn current_user(&self) -> Result<String> {
        self.inner.current_user().await
    }

    async fn pull(&self, pr: &PrRef) -> Result<Pull> {
        let before = self.store.saved::<Pull>(pr, PULL, LASTING);
        let pull = self
            .capped(pr, PULL, STATE_AGE, self.inner.pull(pr))
            .await?;
        self.tidy(pr, &pull, before.as_ref());
        Ok(pull)
    }

    async fn commit_time(&self, pr: &PrRef, sha: &str) -> Result<Timestamp> {
        let name = format!("time-{sha}");
        self.lasting(pr, &name, self.inner.commit_time(pr, sha))
            .await
    }

    async fn checks(&self, pr: &PrRef, sha: &str) -> Result<Vec<Check>> {
        let read = async {
            let checks = self.inner.checks(pr, sha).await?;
            Ok(checks.into_iter().map(KeptCheck::from).collect::<Vec<_>>())
        };
        let kept = self.part(pr, &checks_of(sha), read).await?;
        Ok(kept.into_iter().map(Check::from).collect())
    }

    async fn awaiting_approval(&self, pr: &PrRef, sha: &str) -> Result<Vec<Check>> {
        let name = format!("approvals-{sha}");
        self.part(pr, &name, self.inner.awaiting_approval(pr, sha))
            .await
    }

    async fn annotations(&self, pr: &PrRef, run: u64) -> Result<Vec<String>> {
        // Only those of a completed check run are read, and they stay.
        let name = format!("annotations-{run}");
        self.lasting(pr, &name, self.inner.annotations(pr, run))
            .await
    }

    async fn changes(&self, pr: &PrRef, base: &str, sha: &str) -> Result<Option<String>> {
        let name = format!("changes-{}-{sha}", branch(base));
        let read = self.inner.changes(pr, base, sha);
        // Compared with a branch, it changes as the branch moves on.
        if is_commit(base) {
            self.lasting(pr, &name, read).await
        } else {
            self.part(pr, &name, read).await
        }
    }

    async fn commit_checks(&self, pr: &PrRef) -> Result<Vec<Check>> {
        let read = async {
            let checks = self.inner.commit_checks(pr).await?;
            Ok(checks.into_iter().map(KeptCheck::from).collect::<Vec<_>>())
        };
        let kept = self.part(pr, COMMIT_CHECKS, read).await?;
        Ok(kept.into_iter().map(Check::from).collect())
    }

    async fn commits(&self, pr: &PrRef) -> Result<Vec<String>> {
        // Read anew: a fix was just pushed.
        self.inner.commits(pr).await
    }

    async fn contains(&self, pr: &PrRef, commit: &str, sha: &str) -> Result<bool> {
        // Read anew, like the commits.
        self.inner.contains(pr, commit, sha).await
    }

    async fn earlier_heads(&self, pr: &PrRef) -> Result<Vec<String>> {
        self.part(pr, EARLIER_HEADS, self.inner.earlier_heads(pr))
            .await
    }

    async fn review_threads(&self, pr: &PrRef) -> Result<Vec<Thread>> {
        self.part(pr, THREADS, self.inner.review_threads(pr)).await
    }

    async fn issue_comments(&self, pr: &PrRef) -> Result<Vec<Comment>> {
        self.part(pr, COMMENTS, self.inner.issue_comments(pr)).await
    }

    // Not kept: it is read right after a write, which forgot the comments.
    async fn issue_comments_with(&self, pr: &PrRef, id: u64) -> Result<Vec<Comment>> {
        self.inner.issue_comments_with(pr, id).await
    }

    async fn reviews(&self, pr: &PrRef) -> Result<Vec<Comment>> {
        self.part(pr, REVIEWS, self.inner.reviews(pr)).await
    }

    async fn reply_in_thread(&self, pr: &PrRef, first_comment: u64, body: &str) -> Result<()> {
        let done = self.inner.reply_in_thread(pr, first_comment, body).await;
        self.forget(pr, THREADS);
        done
    }

    async fn resolve_thread(&self, thread_id: &str) -> Result<()> {
        let done = self.inner.resolve_thread(thread_id).await;
        self.forget_read(THREADS);
        done
    }

    async fn post_comment(&self, pr: &PrRef, body: &str) -> Result<u64> {
        let done = self.inner.post_comment(pr, body).await;
        self.forget(pr, COMMENTS);
        done
    }

    async fn delete_comment(&self, pr: &PrRef, id: u64) -> Result<()> {
        let done = self.inner.delete_comment(pr, id).await;
        self.forget(pr, COMMENTS);
        done
    }

    async fn request_reviewer(&self, pr: &PrRef, login: &str) -> Result<()> {
        let done = self.inner.request_reviewer(pr, login).await;
        self.forget(pr, PULL);
        done
    }

    async fn add_label(&self, pr: &PrRef, label: &str) -> Result<()> {
        let done = self.inner.add_label(pr, label).await;
        self.forget(pr, PULL);
        done
    }

    async fn remove_label(&self, pr: &PrRef, label: &str) -> Result<()> {
        let done = self.inner.remove_label(pr, label).await;
        self.forget(pr, PULL);
        done
    }

    async fn file_at(&self, pr: &PrRef, path: &str, git_ref: &str) -> Result<Option<String>> {
        let name = format!("file-{}-{}", branch(git_ref), branch(path));
        let read = self.inner.file_at(pr, path, git_ref);
        self.capped(pr, &name, FILE_AGE, read).await
    }

    async fn label_added_by(&self, pr: &PrRef, label: &str) -> Result<Option<String>> {
        self.inner.label_added_by(pr, label).await
    }

    async fn may_write(&self, pr: &PrRef, login: &str) -> Result<bool> {
        self.inner.may_write(pr, login).await
    }

    async fn open_pulls_at(
        &self,
        pr: &PrRef,
        base: Option<&str>,
        sha: &str,
    ) -> Result<Vec<OpenPull>> {
        self.inner.open_pulls_at(pr, base, sha).await
    }

    async fn statuses(&self, pr: &PrRef, sha: &str) -> Result<Vec<(CommitStatus, Timestamp)>> {
        self.inner.statuses(pr, sha).await
    }

    async fn set_status(&self, pr: &PrRef, sha: &str, status: &CommitStatus) -> Result<()> {
        // The checks of a commit hold its statuses.
        let done = self.inner.set_status(pr, sha, status).await;
        self.forget(pr, &checks_of(sha));
        done
    }

    async fn base_rules(&self, pr: &PrRef, base: &str) -> Result<BaseRules> {
        let name = format!("rules-{}", branch(base));
        self.part(pr, &name, self.inner.base_rules(pr, base)).await
    }

    async fn behind(&self, pr: &PrRef, base: &str, sha: &str) -> Result<bool> {
        let name = format!("behind-{}-{sha}", branch(base));
        self.part(pr, &name, self.inner.behind(pr, base, sha)).await
    }

    async fn merge_methods(&self, pr: &PrRef) -> Result<Vec<MergeMethod>> {
        self.inner.merge_methods(pr).await
    }

    async fn merge(
        &self,
        pr: &PrRef,
        sha: &str,
        method: MergeMethod,
        message: MergeMessage<'_>,
    ) -> Result<Merged> {
        let done = self.inner.merge(pr, sha, method, message).await;
        self.forget(pr, PULL);
        done
    }

    fn listen(&self, pr: &PrRef) -> Listener {
        self.inner.listen(pr)
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;
    use wiremock::MockServer;

    use super::*;
    use crate::forge::github::GitHub;

    const HOUR: Duration = Duration::from_secs(3600);

    /// A skipped check says so in its output and keeps it in the store; a
    /// check that was not skipped leaves it out.
    #[test]
    fn a_skipped_check_says_so() {
        let check = Check {
            name: "lint".into(),
            state: crate::forge::CheckState::Success,
            url: None,
            report: None,
            running: None,
            skipped: true,
            annotations: 2,
        };
        let text = serde_json::to_string(&KeptCheck::from(check.clone())).unwrap();
        let kept: KeptCheck = serde_json::from_str(&text).unwrap();
        assert_eq!(Check::from(kept), check);
        let shown = serde_json::to_value(&check).unwrap();
        assert_eq!(shown["skipped"], true);
        let plain = Check {
            skipped: false,
            ..check
        };
        let shown = serde_json::to_value(&plain).unwrap();
        assert!(shown.get("skipped").is_none(), "{shown}");
    }

    /// Each write forgets the parts it changes, whether it worked or not:
    /// the server here refuses them all.
    #[tokio::test]
    async fn a_write_forgets_the_parts_it_changes() {
        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let pr: PrRef = "octo/repo#7".parse().unwrap();
        let github = GitHub::new(&server.uri(), "token".to_owned()).unwrap();
        let forge = Kept::new(github, store.clone()).max_age(Some(HOUR));
        let check = checks_of("abc");
        let parts = [PULL, THREADS, COMMENTS, check.as_str()];
        let keep = || {
            for name in parts {
                store.save(&pr, name, &0_u32).unwrap();
            }
        };
        let kept = || -> Vec<&str> {
            parts
                .into_iter()
                .filter(|name| store.saved::<u32>(&pr, name, HOUR).is_some())
                .collect()
        };

        // Before the pull request is read, resolving names none of its parts.
        keep();
        forge.resolve_thread("thread").await.unwrap_err();
        assert_eq!(kept(), parts);
        // A kept part that does not read back as one is read anew.
        forge.pull(&pr).await.unwrap_err();
        forge.resolve_thread("thread").await.unwrap_err();
        assert_eq!(kept(), [PULL, COMMENTS, check.as_str()]);

        keep();
        forge.reply_in_thread(&pr, 1, "reply").await.unwrap_err();
        assert_eq!(kept(), [PULL, COMMENTS, check.as_str()]);
        for write in 0..2 {
            keep();
            let failed = match write {
                0 => forge.post_comment(&pr, "comment").await.is_err(),
                _ => forge.delete_comment(&pr, 1).await.is_err(),
            };
            assert!(failed);
            assert_eq!(kept(), [PULL, THREADS, check.as_str()]);
        }
        for write in 0..4 {
            keep();
            let message = MergeMessage::default();
            let failed = match write {
                0 => forge.request_reviewer(&pr, "bot").await.is_err(),
                1 => forge.add_label(&pr, "label").await.is_err(),
                // To remove a label it does not have is fine.
                2 => forge.remove_label(&pr, "label").await.is_ok(),
                _ => forge
                    .merge(&pr, "abc", MergeMethod::Squash, message)
                    .await
                    .is_err(),
            };
            assert!(failed);
            assert_eq!(kept(), [THREADS, COMMENTS, check.as_str()]);
        }
        keep();
        let status = CommitStatus {
            context: "rlp".to_owned(),
            state: super::super::CheckState::Success,
            description: String::new(),
            target_url: None,
        };
        forge.set_status(&pr, "abc", &status).await.unwrap_err();
        assert_eq!(kept(), [PULL, THREADS, COMMENTS]);
    }

    /// A pull request read as merged forgets all but its state once, and
    /// keeps what is read of it from then on, until it is open again; one read
    /// with a new head forgets what only mattered for the earlier head.
    #[tokio::test]
    async fn forgets_what_the_pull_request_no_longer_needs() {
        use wiremock::matchers::path;
        use wiremock::{Mock, ResponseTemplate};

        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let pr: PrRef = "octo/repo#7".parse().unwrap();
        let github = GitHub::new(&server.uri(), "token".to_owned()).unwrap();
        let forge = Kept::new(github, store.clone());
        let serve = |head: &str, state: &str| {
            let body = serde_json::json!({
                "head": { "sha": head }, "base": { "ref": "main" }, "state": state,
            });
            Mock::given(path("/repos/octo/repo/pulls/7"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .up_to_n_times(1)
        };
        let parts = [
            "behind-main-old",
            "changes-main-old",
            "approvals-old",
            "checks-old",
            "behind-main-new",
            THREADS,
            COMMENTS,
            REVIEWS,
            COMMIT_CHECKS,
            EARLIER_HEADS,
        ];
        for name in parts {
            store.save(&pr, name, &0_u32).unwrap();
        }

        // The first read knows no earlier head; the same head again keeps all.
        for _ in 0..2 {
            serve("old", "open").mount(&server).await;
            forge.pull(&pr).await.unwrap();
        }
        assert_eq!(store.names(&pr).len(), 11);
        serve("new", "open").mount(&server).await;
        forge.pull(&pr).await.unwrap();
        assert_eq!(store.names(&pr), ["behind-main-new", "checks-old", PULL]);

        serve("new", "closed").mount(&server).await;
        forge.pull(&pr).await.unwrap();
        assert_eq!(store.names(&pr), [PULL]);
        // What is read of it from then on is kept, also when its state is
        // read again.
        assert_eq!(forge.changes(&pr, "main", "new").await.unwrap(), None);
        serve("new", "closed").mount(&server).await;
        forge.pull(&pr).await.unwrap();
        assert_eq!(store.names(&pr), ["changes-main-new", PULL]);

        // Reopened and merged since, which no command saw.
        let merged = serde_json::json!({
            "head": { "sha": "new" }, "base": { "ref": "main" }, "state": "closed",
            "merged": true, "merge_commit_sha": "sum",
        });
        Mock::given(path("/repos/octo/repo/pulls/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(merged))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        forge.pull(&pr).await.unwrap();
        assert_eq!(store.names(&pr), [PULL]);

        store.save(&pr, THREADS, &0_u32).unwrap();
        serve("new", "open").mount(&server).await;
        forge.pull(&pr).await.unwrap();
        assert_eq!(store.names(&pr), [PULL]);

        // A merge by rlp forgets the state too.
        store.save(&pr, THREADS, &0_u32).unwrap();
        store.forget(&pr, PULL).unwrap();
        serve("new", "closed").mount(&server).await;
        forge.pull(&pr).await.unwrap();
        assert_eq!(store.names(&pr), [PULL]);
    }

    /// However old the parts may be, the state of a pull request is read
    /// again after five minutes and a file of the repository after an hour,
    /// also one that does not exist.
    #[tokio::test]
    async fn reads_the_state_and_files_again_at_any_max_age() {
        use wiremock::matchers::path;
        use wiremock::{Mock, ResponseTemplate};

        let server = MockServer::start().await;
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path());
        let pr: PrRef = "octo/repo#7".parse().unwrap();
        let github = GitHub::new(&server.uri(), "token".to_owned()).unwrap();
        let forge = Kept::new(github, store.clone()).max_age(Some(LASTING));
        let body = serde_json::json!({ "head": { "sha": "a" }, "base": { "ref": "main" } });
        Mock::given(path("/repos/octo/repo/pulls/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        // Makes the kept part look as if it was read `minutes` ago.
        let age = |name: &str, minutes: i64| {
            let file = dir.path().join(format!("github/octo__repo__7.{name}.json"));
            let text = std::fs::read_to_string(&file).unwrap();
            let mut part: serde_json::Value = serde_json::from_str(&text).unwrap();
            let at = Timestamp::now() - jiff::SignedDuration::from_mins(minutes);
            part["at"] = at.to_string().into();
            std::fs::write(&file, part.to_string()).unwrap();
        };
        let file = "file-main-.github%2Frlp.toml";
        let read = async || {
            forge.pull(&pr).await.unwrap();
            let text = forge.file_at(&pr, ".github/rlp.toml", "main").await;
            assert_eq!(text.unwrap(), None);
            server.received_requests().await.unwrap().len()
        };
        assert_eq!(read().await, 2);
        age(PULL, 4);
        age(file, 59);
        assert_eq!(read().await, 2);
        age(PULL, 6);
        assert_eq!(read().await, 3);
        age(file, 61);
        assert_eq!(read().await, 4);
    }

    #[test]
    fn names_a_branch_in_a_file_name() {
        assert_eq!(branch("feat/a%b"), "feat%2Fa%25b");
    }
}
