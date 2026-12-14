//! The hosting service of a pull request, behind a trait so the commands can
//! run against a fake in tests.

pub mod github;

use std::future::Future;

use anyhow::Result;
use jiff::Timestamp;
use serde::Serialize;

use crate::pr_ref::PrRef;

/// A comment on a pull request: in a review thread or on the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    /// The ID the thread is resolved with.
    pub id: String,
    pub resolved: bool,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub comments: Vec<Comment>,
}

/// The state of a pull request that requests depend on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    /// The commit at its head.
    pub head: String,
    pub labels: Vec<String>,
    /// The logins of the users and bots that are asked for a review and
    /// have not given it yet.
    pub reviewers: Vec<String>,
    /// Whether it is open: not closed or merged.
    pub open: bool,
    /// Its web page.
    pub url: Option<String>,
    /// The commit it was merged with, if it was merged.
    pub merged: Option<String>,
}

/// A check of a commit: a check run or a commit status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    /// What a completed check run says, as a comment of its app on the
    /// commit: the name, the title and the summary, on one line each.
    #[serde(skip)]
    pub report: Option<Comment>,
}

/// Whether a check passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

/// Who last changed the text of a comment or review, by its ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editors {
    /// The comments on the conversation that someone other than their
    /// author changed last.
    pub comments: Vec<u64>,
    /// The reviews that someone other than their author changed last.
    pub reviews: Vec<u64>,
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
    /// Every review thread of the pull request.
    fn review_threads(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Thread>>>;
    /// Every comment on the conversation of the pull request.
    fn issue_comments(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Comment>>>;
    /// Every submitted review of the pull request, with its body.
    fn reviews(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Comment>>>;
    /// The comments on the conversation and the reviews of the pull request
    /// that someone other than their author changed last.
    fn editors(&self, pr: &PrRef) -> impl Future<Output = Result<Editors>>;
    /// Replies in the thread that `first_comment` opens.
    fn reply_in_thread(
        &self,
        pr: &PrRef,
        first_comment: u64,
        body: &str,
    ) -> impl Future<Output = Result<()>>;
    fn resolve_thread(&self, thread_id: &str) -> impl Future<Output = Result<()>>;
    /// Comments on the conversation of the pull request.
    fn post_comment(&self, pr: &PrRef, body: &str) -> impl Future<Output = Result<()>>;
    /// Asks `login` for a review of the pull request.
    fn request_reviewer(&self, pr: &PrRef, login: &str) -> impl Future<Output = Result<()>>;
    /// Adds `label` to the pull request.
    fn add_label(&self, pr: &PrRef, label: &str) -> impl Future<Output = Result<()>>;
}
