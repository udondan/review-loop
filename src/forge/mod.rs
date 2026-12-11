//! The hosting service of a pull request, behind a trait so the commands can
//! run against a fake in tests.

pub mod github;

use std::future::Future;

use anyhow::Result;
use jiff::Timestamp;

use crate::pr_ref::PrRef;

/// A comment on a pull request: in a review thread or on the conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    pub id: u64,
    /// The login of the author; `None` for a deleted account.
    pub author: Option<String>,
    pub body: String,
    pub url: String,
    pub created_at: Timestamp,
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
}

/// What `rlp` reads from and writes to a pull request.
pub trait Forge {
    /// The login of the user the token belongs to.
    fn current_user(&self) -> impl Future<Output = Result<String>>;
    /// The head, labels and requested reviewers of the pull request.
    fn pull(&self, pr: &PrRef) -> impl Future<Output = Result<Pull>>;
    /// When the commit `sha` of the pull request was committed.
    fn commit_time(&self, pr: &PrRef, sha: &str) -> impl Future<Output = Result<Timestamp>>;
    /// Every review thread of the pull request.
    fn review_threads(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Thread>>>;
    /// Every comment on the conversation of the pull request.
    fn issue_comments(&self, pr: &PrRef) -> impl Future<Output = Result<Vec<Comment>>>;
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
    /// Comments on the conversation of the pull request.
    fn post_comment(&self, pr: &PrRef, body: &str) -> impl Future<Output = Result<()>>;
    /// Asks `login` for a review of the pull request.
    fn request_reviewer(&self, pr: &PrRef, login: &str) -> impl Future<Output = Result<()>>;
    /// Adds `label` to the pull request.
    fn add_label(&self, pr: &PrRef, label: &str) -> impl Future<Output = Result<()>>;
}
