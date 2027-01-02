//! The hosting service of a pull request, behind a trait so the commands can
//! run against a fake in tests.

pub mod github;
pub mod kept;
mod listen;
mod rules;

use std::future::Future;

use anyhow::Result;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::pr_ref::PrRef;
pub use listen::Listener;

/// A comment on a pull request: in a review thread or on the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: u64,
    /// The login of the author; `None` for a deleted account.
    pub author: Option<String>,
    /// The numeric ID of the author's account, where the service tells it.
    pub author_id: Option<u64>,
    /// Whether someone other than the author changed its text last. Such a
    /// comment no longer says what the author wrote.
    pub edited_by_other: bool,
    pub body: String,
    pub url: String,
    pub created_at: Timestamp,
    /// When its text was last changed, as far as the service tells.
    pub updated_at: Timestamp,
    /// The commit a review comment was made on.
    pub commit: Option<String>,
}

/// A review thread: comments on a line of a file, the first one opens it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    /// The ID the thread is resolved with.
    pub id: String,
    pub resolved: bool,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub comments: Vec<Comment>,
}

/// The state of a pull request that requests depend on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pull {
    /// Its title; empty when unknown, as in what an earlier version kept.
    #[serde(default)]
    pub title: String,
    /// The commit at its head.
    pub head: String,
    /// The branch it is to be merged into.
    pub base: String,
    /// The commit of that branch it was last compared with, which a later
    /// commit of the branch doesn't change; empty when unknown.
    #[serde(default)]
    pub base_sha: String,
    /// The branch it comes from.
    pub branch: String,
    /// Whether it comes from another repository than its base, or from one
    /// that no longer exists.
    pub fork: bool,
    /// The login of the account that opened it; `None` for a deleted one.
    pub author: Option<String>,
    pub labels: Vec<String>,
    /// The logins of the users and bots that are asked for a review and
    /// have not given it yet.
    pub reviewers: Vec<String>,
    /// Whether it is open: not closed or merged.
    pub open: bool,
    /// Whether it conflicts with its base. False while the forge has not
    /// computed it yet.
    pub conflict: bool,
    /// Its web page.
    pub url: Option<String>,
    /// The commit it was merged with, if it was merged.
    pub merged: Option<String>,
}

/// A check of a commit: a check run or a commit status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    /// What a completed check run says, as a comment of its app on the
    /// commit: the name, the title and the summary, on one line each.
    #[serde(skip)]
    pub report: Option<Comment>,
    /// What a check run that has started but not completed says, in the same
    /// form, as of when it started.
    #[serde(skip)]
    pub running: Option<Comment>,
    /// Whether the check run completed as skipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
    /// How many annotations the check run has.
    #[serde(skip)]
    pub annotations: u32,
}

/// What a branch wants of a pull request before a merge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseRules {
    /// Whether it has to be up to date with the branch.
    pub up_to_date: bool,
    /// The names of the checks that have to pass.
    pub checks: Vec<String>,
}

/// Whether a check passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Pending,
    /// Passed, or skipped or neutral.
    Success,
    Failure,
}

impl CheckState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Success => "success",
            Self::Failure => "failure",
        }
    }
}

/// A commit status: the result of one context for a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitStatus {
    pub context: String,
    pub state: CheckState,
    pub description: String,
    pub target_url: Option<String>,
}

/// How a pull request is merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    Squash,
    Merge,
    Rebase,
}

impl MergeMethod {
    /// Every method, in the order `auto` tries them.
    pub const ALL: [Self; 3] = [Self::Squash, Self::Merge, Self::Rebase];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Squash => "squash",
            Self::Merge => "merge",
            Self::Rebase => "rebase",
        }
    }
}

/// The commit message of a merge. Empty parts are the forge's default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeMessage<'a> {
    pub subject: Option<&'a str>,
    pub body: Option<&'a str>,
}

/// What came of asking the forge to merge a pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merged {
    /// Merged, with this commit.
    Done(String),
    /// The forge would not merge it, and says why: for example because
    /// the head changed or the method is not allowed.
    Refused(String),
}

/// Another open pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPull {
    pub number: u64,
    /// The branch it is to be merged into.
    pub base: String,
}

/// The token may not do what was asked.
#[derive(Debug)]
pub struct Forbidden(pub String);

impl std::fmt::Display for Forbidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Forbidden {}

/// GitHub answers no more requests until the rate limit resets.
#[derive(Debug)]
pub struct RateLimited {
    /// What GitHub refused, and why.
    pub message: String,
    /// When to ask again.
    pub until: Timestamp,
}

// The plugin reads the time out of this text.
impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; the limit resets at {}", self.message, self.until)
    }
}

impl std::error::Error for RateLimited {}

/// What `rlp` reads from and writes to a pull request.
pub trait Forge {
    /// The login of the user the token belongs to.
    fn current_user(&self) -> impl Future<Output = Result<String>>;
    /// The head, labels and requested reviewers of the pull request.
    fn pull(&self, pr: &PrRef) -> impl Future<Output = Result<Pull>>;
    /// When the commit `sha` of the pull request was committed.
    fn commit_time(&self, pr: &PrRef, sha: &str) -> impl Future<Output = Result<Timestamp>>;
    /// The latest check runs and commit statuses of the commit `sha`; fails
    /// with `Forbidden` if the token may not read them.
    fn checks(&self, pr: &PrRef, sha: &str) -> impl Future<Output = Result<Vec<Check>>>;
    /// The checks of the commit `sha` whose workflow has a newest run that
    /// waits for approval, as pending, each with the page of that run: an
    /// earlier result no longer counts. None if the token may not read the
    /// runs.
    fn awaiting_approval(&self, pr: &PrRef, sha: &str) -> impl Future<Output = Result<Vec<Check>>>;
    /// The messages of the annotations of the check run `run`.
    fn annotations(&self, pr: &PrRef, run: u64) -> impl Future<Output = Result<Vec<String>>>;
    /// What the commit `sha` changes compared with its merge base with the
    /// branch `base`, in a form where shifted line numbers make no
    /// difference: two commits with equal changes give the same text.
    /// `None` if that can't be told, for example because the changes are
    /// too large or the commit is gone.
    fn changes(
        &self,
        pr: &PrRef,
        base: &str,
        sha: &str,
    ) -> impl Future<Output = Result<Option<String>>>;
    /// The checks of the latest 100 commits of the pull request, as far as
    /// the first 20 apps with 20 check runs each.
    fn commit_checks(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Check>>>;
    /// The commits of the pull request, oldest first; GitHub lists at most
    /// 250.
    fn commits(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<String>>>;
    /// Whether the commit `sha` is `commit` or one it builds on, in whatever
    /// branch; false if there is no such commit.
    fn contains(&self, pr: &PrRef, commit: &str, sha: &str) -> impl Future<Output = Result<bool>>;
    /// The earlier heads of the pull request that force pushes replaced.
    fn earlier_heads(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<String>>>;
    /// Every review thread of the pull request.
    fn review_threads(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Thread>>>;
    /// Every comment on the conversation of the pull request.
    fn issue_comments(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Comment>>>;
    /// Every comment on the conversation of the pull request, read again
    /// while the comment `id`, just written, is not among them: GitHub may
    /// answer for a moment from a copy that lacks the newest comments.
    fn issue_comments_with(
        &self,
        pr: &PrRef,
        id: u64,
    ) -> impl Future<Output = Result<Vec<Comment>>>;
    /// Every submitted review of the pull request, with its body.
    fn reviews(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Comment>>>;
    /// Replies in the thread that `first_comment` opens.
    fn reply_in_thread(
        &self,
        pr: &PrRef,
        first_comment: u64,
        body: &str,
    ) -> impl Future<Output = Result<()>>;
    fn resolve_thread(&self, thread_id: &str) -> impl Future<Output = Result<()>>;
    /// Comments on the conversation of the pull request; the ID of the comment.
    fn post_comment(&self, pr: &PrRef, body: &str) -> impl Future<Output = Result<u64>>;
    /// Deletes a comment of [`Forge::post_comment`].
    fn delete_comment(&self, pr: &PrRef, id: u64) -> impl Future<Output = Result<()>>;
    /// Asks `login` for a review of the pull request.
    fn request_reviewer(&self, pr: &PrRef, login: &str) -> impl Future<Output = Result<()>>;
    /// Adds `label` to the pull request.
    fn add_label(&self, pr: &PrRef, label: &str) -> impl Future<Output = Result<()>>;
    /// Removes `label` from the pull request; one it does not have is fine.
    fn remove_label(&self, pr: &PrRef, label: &str) -> impl Future<Output = Result<()>>;
    /// The text of the file `path` of the repository at `git_ref`; `None`
    /// if there is no such file.
    fn file_at(
        &self,
        pr: &PrRef,
        path: &str,
        git_ref: &str,
    ) -> impl Future<Output = Result<Option<String>>>;
    /// The login of whoever added `label` to the pull request last, if
    /// anyone did.
    fn label_added_by(
        &self,
        pr: &PrRef,
        label: &str,
    ) -> impl Future<Output = Result<Option<String>>>;
    /// Whether `login` may write to the repository of the pull request.
    fn may_write(&self, pr: &PrRef, login: &str) -> impl Future<Output = Result<bool>>;
    /// The open pull requests whose head is the commit `sha`, the pull
    /// request itself included; only those to the branch `base` if given.
    fn open_pulls_at(
        &self,
        pr: &PrRef,
        base: Option<&str>,
        sha: &str,
    ) -> impl Future<Output = Result<Vec<OpenPull>>>;
    /// The latest status of each context of the commit `sha`, with when it
    /// was set.
    fn statuses(
        &self,
        pr: &PrRef,
        sha: &str,
    ) -> impl Future<Output = Result<Vec<(CommitStatus, Timestamp)>>>;
    /// Sets a status of the commit `sha`.
    fn set_status(
        &self,
        pr: &PrRef,
        sha: &str,
        status: &CommitStatus,
    ) -> impl Future<Output = Result<()>>;
    /// What the rules and the protection of the branch `base` want before a
    /// merge, as far as the token may read them.
    fn base_rules(&self, pr: &PrRef, base: &str) -> impl Future<Output = Result<BaseRules>>;
    /// Whether the commit `sha` lacks commits of the branch `base`.
    fn behind(&self, pr: &PrRef, base: &str, sha: &str) -> impl Future<Output = Result<bool>>;
    /// The merge methods the repository of the pull request allows, in the
    /// order of [`MergeMethod::ALL`].
    fn merge_methods(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<MergeMethod>>>;
    /// Merges the pull request with `method`, but only while its head is
    /// the commit `sha`.
    fn merge(
        &self,
        pr: &PrRef,
        sha: &str,
        method: MergeMethod,
        message: MergeMessage<'_>,
    ) -> impl Future<Output = Result<Merged>>;
    /// Starts to listen for changes of the pull request, where the forge
    /// tells of them.
    fn listen(&self, pr: &PrRef) -> Listener;
}
