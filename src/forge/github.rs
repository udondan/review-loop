//! GitHub, through its REST and GraphQL APIs.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{Check, CheckState, Comment, Editors, Forbidden, Forge, Pull, Thread};
use crate::bots::strip_bot_suffix;
use crate::pr_ref::PrRef;

/// The REST API of github.com. The account IDs in the built-in adapters are
/// those of github.com.
const GITHUB_COM: &str = "https://api.github.com";

/// The most items GitHub returns per page.
const PAGE_SIZE: usize = 100;

const THREADS_QUERY: &str = "
query($owner: String!, $repo: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      reviewThreads(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id isResolved path line originalLine
          comments(first: 100) {
            nodes {
              databaseId author { ...actor } editor { ...actor } body url createdAt
              originalCommit { oid }
            }
          }
        }
      }
    }
  }
}
fragment actor on Actor { login ... on Bot { databaseId } ... on User { databaseId } }";

/// Who wrote and who last changed the comments on the conversation or the
/// reviews of a pull request; `{connection}` is `comments` or `reviews`.
const EDITORS_QUERY: &str = "
query Editors($owner: String!, $repo: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      {connection}(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes { databaseId author { ...actor } editor { ...actor } }
      }
    }
  }
}
fragment actor on Actor { login ... on Bot { databaseId } ... on User { databaseId } }";

const RESOLVE_MUTATION: &str = "
mutation($id: ID!) {
  resolveReviewThread(input: { threadId: $id }) { thread { id } }
}";

/// A client for one GitHub instance.
#[derive(Clone)]
pub struct GitHub {
    http: Client,
    api_url: String,
    token: String,
}

impl GitHub {
    /// Leaves out the author IDs of `comments` unless this is github.com: the
    /// IDs of the same bots differ on GitHub Enterprise Server, so the login
    /// decides there.
    fn ids_of_github_com(&self, mut comments: Vec<Comment>) -> Vec<Comment> {
        if self.api_url != GITHUB_COM {
            for comment in &mut comments {
                comment.author_id = None;
            }
        }
        comments
    }
}

// Without the token, which must not end up in logs.
impl std::fmt::Debug for GitHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHub")
            .field("api_url", &self.api_url)
            .finish_non_exhaustive()
    }
}

impl GitHub {
    /// A client for the REST API at `api_url`, such as
    /// `https://api.github.com` or `https://github.example.com/api/v3`.
    pub fn new(api_url: &str, token: String) -> Result<Self> {
        let http = Client::builder()
            .user_agent(concat!("review-loop/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .context("can't set up the HTTP client")?;
        Ok(Self {
            http,
            api_url: api_url.trim_end_matches('/').to_owned(),
            token,
        })
    }

    /// The GraphQL endpoint: `/graphql` next to the REST API on github.com,
    /// `/api/graphql` on GitHub Enterprise Server.
    fn graphql_url(&self) -> String {
        match self.api_url.strip_suffix("/api/v3") {
            Some(host) => format!("{host}/api/graphql"),
            None => format!("{}/graphql", self.api_url),
        }
    }

    fn request(&self, method: Method, url: &str) -> RequestBuilder {
        self.http
            .request(method, url)
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    async fn send(&self, request: RequestBuilder, what: &str) -> Result<Response> {
        let response = request
            .send()
            .await
            .with_context(|| format!("can't reach GitHub to {what}"))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        // A rate limit may be a 403 too, but says nothing about the token.
        let headers = response.headers();
        let limited = headers.contains_key("retry-after")
            || headers
                .get("x-ratelimit-remaining")
                .is_some_and(|n| n == "0");
        let body: Value = response.json().await.unwrap_or_default();
        let message = body["message"].as_str().unwrap_or("no message");
        let refusal = format!("GitHub refused to {what}: {status}: {message}");
        if status == StatusCode::FORBIDDEN && !limited {
            return Err(Forbidden(refusal).into());
        }
        bail!(refusal)
    }

    async fn rest<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        what: &str,
    ) -> Result<T> {
        let mut request = self.request(method, &format!("{}/{path}", self.api_url));
        if let Some(body) = body {
            request = request.json(&body);
        }
        self.send(request, what)
            .await?
            .json()
            .await
            .with_context(|| format!("unexpected answer from GitHub to {what}"))
    }

    /// Every page of the list at `path`.
    async fn pages<T: DeserializeOwned>(&self, path: &str, what: &str) -> Result<Vec<T>> {
        self.pages_in(path, what, |batch: Vec<T>| batch).await
    }

    /// Every page of a list that `items_of` takes out of each answer.
    async fn pages_in<P: DeserializeOwned, T>(
        &self,
        path: &str,
        what: &str,
        items_of: impl Fn(P) -> Vec<T>,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        for page in 1.. {
            let url = format!("{path}?per_page={PAGE_SIZE}&page={page}");
            let batch = items_of(self.rest(Method::GET, &url, None, what).await?);
            let last = batch.len() < PAGE_SIZE;
            items.extend(batch);
            if last {
                break;
            }
        }
        Ok(items)
    }

    async fn graphql<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
        what: &str,
    ) -> Result<T> {
        let request = self
            .request(Method::POST, &self.graphql_url())
            .json(&json!({ "query": query, "variables": variables }));
        let answer: GraphQlAnswer<T> = self
            .send(request, what)
            .await?
            .json()
            .await
            .with_context(|| format!("unexpected answer from GitHub to {what}"))?;
        if let Some(error) = answer.errors.first() {
            bail!("GitHub refused to {what}: {}", error.message);
        }
        answer
            .data
            .with_context(|| format!("unexpected answer from GitHub to {what}"))
    }
}

impl GitHub {
    /// The IDs of the comments or reviews (`connection`) of the pull request
    /// that someone other than their author changed last.
    async fn edited(&self, pr: &PrRef, connection: &str) -> Result<Vec<u64>> {
        let what = format!("read who changed the {connection} of {pr}");
        let query = EDITORS_QUERY.replace("{connection}", connection);
        let mut edited = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let variables = json!({
                "owner": pr.owner(),
                "repo": pr.repo(),
                "number": pr.number(),
                "after": after,
            });
            let data: EditorsData = self.graphql(&query, variables, &what).await?;
            let page = data
                .repository
                .and_then(|r| r.pull_request)
                .with_context(|| format!("{pr} not found"))?
                .connection;
            edited.extend(page.nodes.into_iter().filter_map(|n| {
                edited_by_other(n.author.as_ref(), n.editor.as_ref())
                    .then_some(n.database_id)
                    .flatten()
            }));
            match page.page_info.end_cursor {
                Some(cursor) if page.page_info.has_next_page => after = Some(cursor),
                _ => return Ok(edited),
            }
        }
    }
}

#[derive(Deserialize)]
struct GraphQlAnswer<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

#[derive(Deserialize)]
struct GraphQlError {
    message: String,
}

#[derive(Deserialize)]
struct ThreadsData {
    repository: Option<RepositoryNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryNode {
    pull_request: Option<PullRequestNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestNode {
    review_threads: Connection<ThreadNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    #[serde(default)]
    page_info: PageInfo,
    nodes: Vec<T>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadNode {
    id: String,
    is_resolved: bool,
    path: Option<String>,
    line: Option<u64>,
    original_line: Option<u64>,
    comments: Connection<ThreadCommentNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadCommentNode {
    database_id: u64,
    author: Option<Login>,
    editor: Option<Login>,
    body: String,
    url: String,
    created_at: Timestamp,
    original_commit: Option<Oid>,
}

/// An account: a user or a bot. GraphQL only tells the ID of some kinds.
#[derive(Deserialize)]
struct Login {
    login: String,
    #[serde(alias = "databaseId")]
    id: Option<u64>,
}

impl Login {
    fn is(&self, other: &Self) -> bool {
        match (self.id, other.id) {
            (Some(a), Some(b)) => a == b,
            _ => strip_bot_suffix(&self.login).eq_ignore_ascii_case(strip_bot_suffix(&other.login)),
        }
    }
}

/// Whether `editor` is someone other than `author`. A comment of a deleted
/// account that someone changed was changed by someone else.
fn edited_by_other(author: Option<&Login>, editor: Option<&Login>) -> bool {
    editor.is_some_and(|e| author.is_none_or(|a| !a.is(e)))
}

#[derive(Deserialize)]
struct EditorsData {
    repository: Option<EditorsRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditorsRepository {
    pull_request: Option<EditorsPull>,
}

/// The one connection the query asks for, under its name.
#[derive(Deserialize)]
struct EditorsPull {
    #[serde(alias = "comments", alias = "reviews")]
    connection: Connection<EditedNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditedNode {
    database_id: Option<u64>,
    author: Option<Login>,
    editor: Option<Login>,
}

#[derive(Deserialize)]
struct Oid {
    oid: String,
}

#[derive(Deserialize)]
struct IssueComment {
    id: u64,
    user: Option<Login>,
    body: Option<String>,
    html_url: String,
    created_at: Timestamp,
    updated_at: Option<Timestamp>,
}

/// A review; one that is still pending has no `submitted_at`. A dismissed
/// one no longer counts.
#[derive(Deserialize)]
struct Review {
    id: u64,
    user: Option<Login>,
    body: Option<String>,
    html_url: String,
    submitted_at: Option<Timestamp>,
    commit_id: Option<String>,
    #[serde(default)]
    state: String,
}

#[derive(Deserialize)]
struct PullRequest {
    head: Head,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    requested_reviewers: Vec<Login>,
    state: Option<String>,
    html_url: Option<String>,
    #[serde(default)]
    merged: bool,
    merge_commit_sha: Option<String>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    #[serde(default)]
    id: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    html_url: Option<String>,
    completed_at: Option<Timestamp>,
    app: Option<App>,
    #[serde(default)]
    output: CheckOutput,
}

#[derive(Deserialize)]
struct App {
    slug: String,
}

#[derive(Default, Deserialize)]
struct CheckOutput {
    title: Option<String>,
    summary: Option<String>,
}

impl CheckRun {
    /// What the completed run says about the commit `sha`.
    fn report(&self, sha: &str) -> Option<Comment> {
        let (app, at) = (self.app.as_ref()?, self.completed_at?);
        let text = |part: &Option<String>| part.clone().unwrap_or_default();
        Some(Comment {
            id: self.id,
            author: Some(format!("{}[bot]", app.slug)),
            author_id: None,
            edited_by_other: false,
            body: format!(
                "{}\n{}\n{}",
                self.name,
                text(&self.output.title),
                text(&self.output.summary)
            ),
            url: text(&self.html_url),
            created_at: at,
            updated_at: at,
            commit: Some(sha.to_owned()),
        })
    }

    fn into_check(self, sha: &str) -> Check {
        let state = match (self.status.as_str(), self.conclusion.as_deref()) {
            ("completed", Some("success" | "neutral" | "skipped")) => CheckState::Success,
            ("completed", _) => CheckState::Failure,
            _ => CheckState::Pending,
        };
        Check {
            report: self.report(sha),
            name: self.name,
            state,
            url: self.html_url,
        }
    }
}

#[derive(Deserialize)]
struct CombinedStatus {
    statuses: Vec<CommitStatus>,
}

#[derive(Deserialize)]
struct CommitStatus {
    context: String,
    state: String,
    target_url: Option<String>,
}

impl From<CommitStatus> for Check {
    fn from(status: CommitStatus) -> Self {
        let state = match status.state.as_str() {
            "success" => CheckState::Success,
            "pending" => CheckState::Pending,
            _ => CheckState::Failure,
        };
        Self {
            name: status.context,
            state,
            url: status.target_url,
            report: None,
        }
    }
}

#[derive(Deserialize)]
struct CommitInfo {
    commit: GitCommit,
}

#[derive(Deserialize)]
struct GitCommit {
    committer: Signature,
}

#[derive(Deserialize)]
struct Signature {
    date: Timestamp,
}

impl From<ThreadNode> for Thread {
    fn from(node: ThreadNode) -> Self {
        Self {
            id: node.id,
            resolved: node.is_resolved,
            path: node.path,
            line: node.line.or(node.original_line),
            comments: node
                .comments
                .nodes
                .into_iter()
                .map(|c| Comment {
                    id: c.database_id,
                    edited_by_other: edited_by_other(c.author.as_ref(), c.editor.as_ref()),
                    author_id: c.author.as_ref().and_then(|a| a.id),
                    author: c.author.map(|a| a.login),
                    body: c.body,
                    url: c.url,
                    created_at: c.created_at,
                    updated_at: c.created_at,
                    commit: c.original_commit.map(|o| o.oid),
                })
                .collect(),
        }
    }
}

impl Forge for GitHub {
    async fn current_user(&self) -> Result<String> {
        let user: Login = self
            .rest(Method::GET, "user", None, "read the current user")
            .await?;
        Ok(user.login)
    }

    async fn pull(&self, pr: &PrRef) -> Result<Pull> {
        let path = format!("repos/{}/{}/pulls/{}", pr.owner(), pr.repo(), pr.number());
        let pull: PullRequest = self
            .rest(Method::GET, &path, None, &format!("read {pr}"))
            .await?;
        Ok(Pull {
            head: pull.head.sha,
            labels: pull.labels.into_iter().map(|l| l.name).collect(),
            reviewers: pull
                .requested_reviewers
                .into_iter()
                .map(|r| r.login)
                .collect(),
            open: pull.state.as_deref() != Some("closed"),
            url: pull.html_url,
            merged: pull.merge_commit_sha.filter(|_| pull.merged),
        })
    }

    async fn commit_time(&self, pr: &PrRef, sha: &str) -> Result<Timestamp> {
        let path = format!("repos/{}/{}/commits/{sha}", pr.owner(), pr.repo());
        let info: CommitInfo = self
            .rest(
                Method::GET,
                &path,
                None,
                &format!("read commit {sha} of {pr}"),
            )
            .await?;
        Ok(info.commit.committer.date)
    }

    async fn checks(&self, pr: &PrRef, sha: &str) -> Result<Vec<Check>> {
        let base = format!("repos/{}/{}/commits/{sha}", pr.owner(), pr.repo());
        let what = format!("read the checks of {sha}");
        let runs = self
            .pages_in(&format!("{base}/check-runs"), &what, |p: CheckRuns| {
                p.check_runs
            })
            .await?;
        let statuses = self
            .pages_in(&format!("{base}/status"), &what, |p: CombinedStatus| {
                p.statuses
            })
            .await?;
        Ok(runs
            .into_iter()
            .map(|run| run.into_check(sha))
            .chain(statuses.into_iter().map(Check::from))
            .collect())
    }

    async fn review_threads(&self, pr: &PrRef) -> Result<Vec<Thread>> {
        let what = format!("read the review threads of {pr}");
        let mut threads = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let variables = json!({
                "owner": pr.owner(),
                "repo": pr.repo(),
                "number": pr.number(),
                "after": after,
            });
            let data: ThreadsData = self.graphql(THREADS_QUERY, variables, &what).await?;
            let page = data
                .repository
                .and_then(|r| r.pull_request)
                .with_context(|| format!("{pr} not found"))?
                .review_threads;
            threads.extend(page.nodes.into_iter().map(|node| {
                let mut thread = Thread::from(node);
                thread.comments = self.ids_of_github_com(thread.comments);
                thread
            }));
            match page.page_info.end_cursor {
                Some(cursor) if page.page_info.has_next_page => after = Some(cursor),
                _ => return Ok(threads),
            }
        }
    }

    async fn issue_comments(&self, pr: &PrRef) -> Result<Vec<Comment>> {
        let path = format!(
            "repos/{}/{}/issues/{}/comments",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let comments: Vec<IssueComment> = self
            .pages(&path, &format!("read the comments of {pr}"))
            .await?;
        Ok(self.ids_of_github_com(
            comments
                .into_iter()
                .map(|c| Comment {
                    id: c.id,
                    author_id: c.user.as_ref().and_then(|u| u.id),
                    author: c.user.map(|u| u.login),
                    edited_by_other: false,
                    body: c.body.unwrap_or_default(),
                    url: c.html_url,
                    created_at: c.created_at,
                    updated_at: c.updated_at.unwrap_or(c.created_at),
                    commit: None,
                })
                .collect(),
        ))
    }

    async fn reviews(&self, pr: &PrRef) -> Result<Vec<Comment>> {
        let path = format!(
            "repos/{}/{}/pulls/{}/reviews",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let reviews: Vec<Review> = self
            .pages(&path, &format!("read the reviews of {pr}"))
            .await?;
        let reviews = reviews
            .into_iter()
            .filter(|r| r.state != "DISMISSED")
            .filter_map(|r| {
                let at = r.submitted_at?;
                Some(Comment {
                    id: r.id,
                    author_id: r.user.as_ref().and_then(|u| u.id),
                    author: r.user.map(|u| u.login),
                    edited_by_other: false,
                    body: r.body.unwrap_or_default(),
                    url: r.html_url,
                    created_at: at,
                    updated_at: at,
                    commit: r.commit_id,
                })
            })
            .collect::<Vec<_>>();
        Ok(self.ids_of_github_com(reviews))
    }

    async fn editors(&self, pr: &PrRef) -> Result<Editors> {
        Ok(Editors {
            comments: self.edited(pr, "comments").await?,
            reviews: self.edited(pr, "reviews").await?,
        })
    }

    async fn reply_in_thread(&self, pr: &PrRef, first_comment: u64, body: &str) -> Result<()> {
        let path = format!(
            "repos/{}/{}/pulls/{}/comments/{first_comment}/replies",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("reply to comment {first_comment}");
        let _: Value = self
            .rest(Method::POST, &path, Some(json!({ "body": body })), &what)
            .await?;
        Ok(())
    }

    async fn resolve_thread(&self, thread_id: &str) -> Result<()> {
        let what = format!("resolve thread {thread_id}");
        let _: Value = self
            .graphql(RESOLVE_MUTATION, json!({ "id": thread_id }), &what)
            .await?;
        Ok(())
    }

    async fn post_comment(&self, pr: &PrRef, body: &str) -> Result<()> {
        let path = format!(
            "repos/{}/{}/issues/{}/comments",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("comment on {pr}");
        let _: Value = self
            .rest(Method::POST, &path, Some(json!({ "body": body })), &what)
            .await?;
        Ok(())
    }

    async fn request_reviewer(&self, pr: &PrRef, login: &str) -> Result<()> {
        let path = format!(
            "repos/{}/{}/pulls/{}/requested_reviewers",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("request a review of {pr} from {login}");
        let body = json!({ "reviewers": [login] });
        let _: Value = self.rest(Method::POST, &path, Some(body), &what).await?;
        Ok(())
    }

    async fn add_label(&self, pr: &PrRef, label: &str) -> Result<()> {
        let path = format!(
            "repos/{}/{}/issues/{}/labels",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("add the label {label} to {pr}");
        let body = json!({ "labels": [label] });
        let _: Value = self.rest(Method::POST, &path, Some(body), &what).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_author_ids_only_on_github_com() {
        let at = Timestamp::UNIX_EPOCH;
        let comment = Comment {
            id: 1,
            author: Some("a-bot[bot]".into()),
            author_id: Some(7),
            edited_by_other: false,
            body: String::new(),
            url: String::new(),
            created_at: at,
            updated_at: at,
            commit: None,
        };
        let ids = |api: &str| {
            GitHub::new(api, String::new())
                .unwrap()
                .ids_of_github_com(vec![comment.clone()])[0]
                .author_id
        };
        assert_eq!(ids("https://api.github.com"), Some(7));
        assert_eq!(ids("https://github.example.com/api/v3"), None);
    }

    #[test]
    fn graphql_endpoint() {
        let url = |api: &str| GitHub::new(api, String::new()).unwrap().graphql_url();
        assert_eq!(
            url("https://api.github.com"),
            "https://api.github.com/graphql"
        );
        assert_eq!(
            url("https://api.github.com/"),
            "https://api.github.com/graphql"
        );
        assert_eq!(
            url("https://github.example.com/api/v3"),
            "https://github.example.com/api/graphql"
        );
    }
}
