//! GitHub, through its REST and GraphQL APIs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use reqwest::header::{ETAG, IF_NONE_MATCH};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::rules::{BranchRule, RequiredChecks, wanted};
use super::{
    BaseRules, Check, CheckState, Comment, CommitStatus, Forbidden, Forge, Listener, MergeMessage,
    MergeMethod, Merged, OpenPull, Pull, RateLimited, Thread,
};
use crate::bots::strip_bot_suffix;
use crate::pr_ref::PrRef;
use crate::store::{Answer, Store};
use answer::{
    accepted, header, limited_until, names_limit, parsed, reach, reach_again, read_until,
};

mod answer;
mod approval;
mod events;

/// The REST API of github.com. The account IDs in the built-in adapters are
/// those of github.com.
const GITHUB_COM: &str = "https://api.github.com";

/// The largest file `file_at` reads.
const MAX_FILE_SIZE: usize = 1 << 20;

/// The media type of the answers.
const JSON: &str = "application/vnd.github+json";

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

/// The commits that force pushes to the head branch of a pull request
/// replaced.
const COMMIT_CHECKS_QUERY: &str = "
query($owner: String!, $repo: String!, $number: Int!) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      commits(last: 100) {
        nodes { commit { oid checkSuites(first: 20) { nodes {
          app { slug }
          checkRuns(first: 20) { nodes {
            databaseId name status conclusion url completedAt title summary
          } }
        } } } }
      }
    }
  }
}";

const FORCE_PUSHES_QUERY: &str = "
query($owner: String!, $repo: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      timelineItems(first: 100, after: $after, itemTypes: [HEAD_REF_FORCE_PUSHED_EVENT]) {
        pageInfo { hasNextPage endCursor }
        nodes { ... on HeadRefForcePushedEvent { beforeCommit { oid } } }
      }
    }
  }
}";

/// The most files GitHub lists in a comparison of two commits; a
/// comparison with that many may be cut off.
const MAX_COMPARED_FILES: usize = 300;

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
    /// What `changes` found, by repository, base branch and commit.
    changes: Arc<Mutex<HashMap<String, Option<String>>>>,
    /// Where answers are kept, to ask only whether they changed.
    answers: Option<Store>,
    /// How long to wait before each further try of a read.
    pauses: &'static [Duration],
    /// The command that listens for events where GitHub has no event
    /// subscriptions for rlp; none if empty.
    events_command: Vec<String>,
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
            changes: Arc::default(),
            answers: None,
            pauses: &[],
            events_command: Vec::new(),
        })
    }

    /// Asks again for what GitHub could not answer for the moment (500, 502,
    /// 503 or 504, or a failed connection), after each of `pauses`. Only
    /// reads: a write may have happened all the same.
    #[must_use]
    pub fn retrying(mut self, pauses: &'static [Duration]) -> Self {
        self.pauses = pauses;
        self
    }

    /// Listens for events with `command`, such as `gh event listen`, where
    /// GitHub does not enable its event subscriptions for rlp.
    #[must_use]
    pub fn listening_through(mut self, command: Vec<String>) -> Self {
        self.events_command = command;
        self
    }

    /// Keeps the answers of the REST API in `store`. What was read before is
    /// then asked for with its `ETag`: an answer that did not change does
    /// not count against the rate limit.
    #[must_use]
    pub fn keeping(mut self, store: Store) -> Self {
        self.answers = Some(store);
        self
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
        self.request_as(method, url, JSON)
    }

    /// A request for the media type `accept`.
    fn request_as(&self, method: Method, url: &str, accept: &str) -> RequestBuilder {
        self.http
            .request(method, url)
            .bearer_auth(&self.token)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    async fn send(&self, request: RequestBuilder, what: &str) -> Result<Response> {
        accepted(reach(request, what).await?, what).await
    }

    /// Like `send`, but `None` where GitHub answers that there is no such
    /// thing.
    async fn send_optional(&self, request: RequestBuilder, what: &str) -> Result<Option<Response>> {
        let response = reach(request, what).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        accepted(response, what).await.map(Some)
    }

    /// The body of the answer to a GET of `url`, as the media type `accept`;
    /// `None` where GitHub answers with one of `missing`.
    async fn get(
        &self,
        url: &str,
        accept: &str,
        missing: &[StatusCode],
        what: &str,
    ) -> Result<Option<String>> {
        let kept = self.answers.as_ref().and_then(|s| s.answer(url, accept));
        let mut request = self.request_as(Method::GET, url, accept);
        if let Some(kept) = &kept {
            request = request.header(IF_NONE_MATCH, &kept.etag);
        }
        let response = Box::pin(reach_again(request, what, self.pauses)).await?;
        if let Some(kept) = kept
            && response.status() == StatusCode::NOT_MODIFIED
        {
            let store = self.answers.iter();
            store.for_each(|store| store.used_answer(url, accept));
            return Ok(Some(kept.body));
        }
        if missing.contains(&response.status()) {
            return Ok(None);
        }
        let response = accepted(response, what).await?;
        let etag = header(response.headers(), ETAG.as_str()).map(ToOwned::to_owned);
        // A read error is rare; the message is built in any case.
        let body = response
            .text()
            .await
            .context(format!("unexpected answer from GitHub to {what}"))?;
        if let (Some(store), Some(etag)) = (&self.answers, etag) {
            let answer = Answer {
                url: url.to_owned(),
                accept: accept.to_owned(),
                etag,
                body,
            };
            // Not kept, it is read in full the next time.
            let _ = store.keep_answer(&answer);
            return Ok(Some(answer.body));
        }
        Ok(Some(body))
    }

    /// The answer to a GET of `path`, or `None` where there is no such thing.
    async fn get_optional<T: DeserializeOwned>(&self, path: &str, what: &str) -> Result<Option<T>> {
        let url = format!("{}/{path}", self.api_url);
        self.get(&url, JSON, &[StatusCode::NOT_FOUND], what)
            .await?
            .map(|body| parsed(&body, what))
            .transpose()
    }

    /// The answer to a GET of `path`.
    async fn read<T: DeserializeOwned>(&self, path: &str, what: &str) -> Result<T> {
        let url = format!("{}/{path}", self.api_url);
        let body = self.get(&url, JSON, &[], what).await?;
        parsed(&body.unwrap_or_default(), what)
    }

    /// Writes `body` to `path` with `method`; returns the answer.
    async fn rest<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Value,
        what: &str,
    ) -> Result<T> {
        let request = self
            .request(method, &format!("{}/{path}", self.api_url))
            .json(&body);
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
            let join = if path.contains('?') { '&' } else { '?' };
            let url = format!("{path}{join}per_page={PAGE_SIZE}&page={page}");
            let batch = items_of(self.read(&url, what).await?);
            let last = batch.len() < PAGE_SIZE;
            items.extend(batch);
            if last {
                break;
            }
        }
        Ok(items)
    }

    /// The answer to a GraphQL `query`, or to a mutation.
    async fn graphql<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
        what: &str,
    ) -> Result<T> {
        let request = self
            .request(Method::POST, &self.graphql_url())
            .json(&json!({ "query": query, "variables": variables }));
        let reads = query != RESOLVE_MUTATION;
        let pauses = if reads { self.pauses } else { &[] };
        let response = accepted(Box::pin(reach_again(request, what, pauses)).await?, what).await?;
        let until = limited_until(response.headers());
        let answer: GraphQlAnswer<T> = response
            .json()
            .await
            .with_context(|| format!("unexpected answer from GitHub to {what}"))?;
        if let Some(error) = answer.errors.first() {
            let refusal = format!("GitHub refused to {what}: {}", error.message);
            // A rate limit comes with the status 200 here.
            if error.kind.as_deref() == Some("RATE_LIMITED") || names_limit(&error.message) {
                return Err(RateLimited::new(refusal, until).into());
            }
            bail!(refusal);
        }
        answer
            .data
            .with_context(|| format!("unexpected answer from GitHub to {what}"))
    }
}

/// `name`, such as a branch, as one segment of a URL path: `/`, `#`, `?`
/// and the like would change which resource it names.
fn segment(name: &str) -> String {
    let mut url = reqwest::Url::parse("http://host/").expect("a valid URL");
    url.path_segments_mut()
        .expect("a URL with a path")
        .push(name);
    url.path()[1..].to_owned()
}

/// `result`, or `None` if the token may not read it.
fn readable<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.is::<Forbidden>() => Ok(None),
        Err(err) => Err(err),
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
    #[serde(rename = "type")]
    kind: Option<String>,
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
#[serde(rename_all = "camelCase")]
struct CommitChecksData {
    repository: Option<CommitChecksRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitChecksRepository {
    pull_request: Option<CommitChecksPull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitChecksPull {
    commits: Connection<PullCommit>,
}

#[derive(Deserialize)]
struct PullCommit {
    commit: CommitSuites,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitSuites {
    oid: String,
    check_suites: Connection<CheckSuite>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckSuite {
    app: Option<App>,
    check_runs: Connection<SuiteRun>,
}

/// A check run as the GraphQL API names its fields.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuiteRun {
    #[serde(default)]
    database_id: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    url: Option<String>,
    completed_at: Option<Timestamp>,
    title: Option<String>,
    summary: Option<String>,
}

impl CommitSuites {
    /// The checks of the commit.
    fn into_checks(self) -> Vec<Check> {
        let oid = self.oid;
        self.check_suites
            .nodes
            .into_iter()
            .flat_map(|suite| {
                let CheckSuite { app, check_runs } = suite;
                check_runs
                    .nodes
                    .into_iter()
                    .map(move |run| run.into_run(app.as_ref()))
            })
            .map(|run| run.into_check(&oid))
            .collect()
    }
}

impl SuiteRun {
    /// The run as the REST API has it, by the app `app` of its suite.
    fn into_run(self, app: Option<&App>) -> CheckRun {
        CheckRun {
            id: self.database_id,
            name: self.name,
            status: self.status.to_lowercase(),
            conclusion: self.conclusion.map(|c| c.to_lowercase()),
            html_url: self.url,
            started_at: None,
            completed_at: self.completed_at,
            app: app.map(|a| App {
                slug: a.slug.clone(),
            }),
            output: CheckOutput {
                title: self.title,
                summary: self.summary,
                // Only the head's are read.
                annotations_count: 0,
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForcePushesData {
    repository: Option<ForcePushesRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForcePushesRepository {
    pull_request: Option<ForcePushesPull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForcePushesPull {
    timeline_items: Connection<ForcePush>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForcePush {
    /// Null where the commit is gone.
    before_commit: Option<Oid>,
}

/// Two commits compared: the second with its merge base with the first.
#[derive(Deserialize)]
struct Comparison {
    files: Vec<ComparedFile>,
}

/// How far a commit is behind a branch or another commit.
#[derive(Deserialize)]
struct Distance {
    behind_by: u64,
}

#[derive(Deserialize)]
struct ComparedFile {
    filename: String,
    previous_filename: Option<String>,
    status: String,
    /// The blob of the file at the second commit.
    sha: Option<String>,
    /// Missing for a binary file or a large diff.
    patch: Option<String>,
}

/// What `comparison` changes, without the line numbers of its hunks; `None`
/// if GitHub may have left out files or a change can't be told.
fn changes_of(comparison: Comparison) -> Option<String> {
    if comparison.files.len() >= MAX_COMPARED_FILES {
        return None;
    }
    let mut files = Vec::with_capacity(comparison.files.len());
    for file in comparison.files {
        let change: Vec<&str> = match (&file.patch, &file.sha) {
            (Some(patch), _) => patch.lines().map(without_line_numbers).collect(),
            // A file added or removed whole is the same change if its
            // content is the same. What else changed in a file without a
            // patch, such as its mode or binary content, is unknown.
            (None, Some(sha)) if matches!(file.status.as_str(), "added" | "removed") => {
                vec![sha.as_str()]
            }
            (None, _) => return None,
        };
        files.push(json!([
            file.filename,
            file.previous_filename,
            file.status,
            change
        ]));
    }
    files.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
    // JSON keeps names and lines apart, whatever they hold.
    Some(Value::Array(files).to_string())
}

/// `line` without the line numbers, if it starts a hunk: `@@ -1,2 +3,4 @@
/// fn f` becomes `@@ fn f`.
fn without_line_numbers(line: &str) -> &str {
    line.strip_prefix("@@ ")
        .and_then(|rest| rest.find("@@").map(|end| &line[end + 3..]))
        .unwrap_or(line)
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
    #[serde(default)]
    title: String,
    head: Head,
    base: Base,
    user: Option<Login>,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    requested_reviewers: Vec<Login>,
    state: Option<String>,
    html_url: Option<String>,
    #[serde(default)]
    merged: bool,
    merge_commit_sha: Option<String>,
    /// Null while GitHub has not computed it yet.
    mergeable: Option<bool>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
    #[serde(rename = "ref", default)]
    name: String,
    /// Null when the repository it comes from was deleted.
    repo: Option<Repo>,
}

#[derive(Deserialize)]
struct Base {
    #[serde(rename = "ref")]
    name: String,
    /// The commit of the branch the pull request was last compared with.
    #[serde(default)]
    sha: String,
    repo: Option<Repo>,
}

#[derive(Deserialize)]
struct Repo {
    full_name: String,
}

/// A pull request that contains a commit.
#[derive(Deserialize)]
struct PullOfCommit {
    number: u64,
    state: String,
    head: Head,
    base: Base,
}

/// An event of the timeline of an issue or pull request.
#[derive(Deserialize)]
struct IssueEvent {
    event: String,
    actor: Option<Login>,
    label: Option<Label>,
}

#[derive(Deserialize)]
struct Permission {
    permission: String,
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
    started_at: Option<Timestamp>,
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
    #[serde(default)]
    annotations_count: u32,
}

/// A commit of a pull request, as the list of its commits names it.
#[derive(Deserialize)]
struct Listed {
    sha: String,
}

#[derive(Deserialize)]
struct Annotation {
    message: String,
}

impl CheckRun {
    /// What the run says about the commit `sha`, as of `at`.
    fn report(&self, sha: &str, at: Option<Timestamp>) -> Option<Comment> {
        let (app, at) = (self.app.as_ref()?, at?);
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
        let running = (self.status != "completed")
            .then(|| self.report(sha, self.started_at))
            .flatten();
        Check {
            report: self.report(sha, self.completed_at),
            running,
            skipped: self.status == "completed" && self.conclusion.as_deref() == Some("skipped"),
            annotations: self.output.annotations_count,
            name: self.name,
            state,
            url: self.html_url,
        }
    }
}

#[derive(Deserialize)]
struct CombinedStatus {
    statuses: Vec<StatusNode>,
}

#[derive(Deserialize)]
struct StatusNode {
    context: String,
    state: String,
    description: Option<String>,
    target_url: Option<String>,
    created_at: Option<Timestamp>,
}

impl StatusNode {
    fn check_state(&self) -> CheckState {
        match self.state.as_str() {
            "success" => CheckState::Success,
            "pending" => CheckState::Pending,
            _ => CheckState::Failure,
        }
    }
}

impl From<StatusNode> for Check {
    fn from(status: StatusNode) -> Self {
        Self {
            state: status.check_state(),
            name: status.context,
            url: status.target_url,
            report: None,
            running: None,
            skipped: false,
            annotations: 0,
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
        let user: Login = self.read("user", "read the current user").await?;
        Ok(user.login)
    }

    async fn pull(&self, pr: &PrRef) -> Result<Pull> {
        let path = format!("repos/{}/{}/pulls/{}", pr.owner(), pr.repo(), pr.number());
        let pull: PullRequest = self.read(&path, &format!("read {pr}")).await?;
        let fork = match (&pull.head.repo, &pull.base.repo) {
            (Some(head), Some(base)) => !head.full_name.eq_ignore_ascii_case(&base.full_name),
            _ => true,
        };
        Ok(Pull {
            title: pull.title,
            head: pull.head.sha,
            base: pull.base.name,
            base_sha: pull.base.sha,
            branch: pull.head.name,
            fork,
            author: pull.user.map(|u| u.login),
            labels: pull.labels.into_iter().map(|l| l.name).collect(),
            reviewers: pull
                .requested_reviewers
                .into_iter()
                .map(|r| r.login)
                .collect(),
            open: pull.state.as_deref() != Some("closed"),
            conflict: pull.mergeable == Some(false),
            url: pull.html_url,
            merged: pull.merge_commit_sha.filter(|_| pull.merged),
        })
    }

    async fn commit_time(&self, pr: &PrRef, sha: &str) -> Result<Timestamp> {
        let path = format!("repos/{}/{}/commits/{sha}", pr.owner(), pr.repo());
        let info: CommitInfo = self
            .read(&path, &format!("read commit {sha} of {pr}"))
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

    async fn awaiting_approval(&self, pr: &PrRef, sha: &str) -> Result<Vec<Check>> {
        // Boxed, as it makes the futures around it large.
        Box::pin(approval::read(self, pr, sha)).await
    }

    async fn annotations(&self, pr: &PrRef, run: u64) -> Result<Vec<String>> {
        let path = format!(
            "repos/{}/{}/check-runs/{run}/annotations",
            pr.owner(),
            pr.repo()
        );
        let what = format!("read the annotations of the check run {run}");
        let annotations: Vec<Annotation> = self.pages(&path, &what).await?;
        Ok(annotations.into_iter().map(|a| a.message).collect())
    }

    async fn changes(&self, pr: &PrRef, base: &str, sha: &str) -> Result<Option<String>> {
        let key = format!("{}/{} {base} {sha}", pr.owner(), pr.repo());
        if let Some(known) = self.changes.lock().expect("not poisoned").get(&key) {
            return Ok(known.clone());
        }
        let url = format!(
            "{}/repos/{}/{}/compare/{}...{sha}",
            self.api_url,
            pr.owner(),
            pr.repo(),
            segment(base)
        );
        let what = format!("compare {sha} with {base}");
        // The commit is gone, or has no history in common with the base.
        let missing = [StatusCode::NOT_FOUND, StatusCode::UNPROCESSABLE_ENTITY];
        let changes = match self.get(&url, JSON, &missing, &what).await? {
            Some(body) => changes_of(parsed(&body, &what)?),
            None => None,
        };
        self.changes
            .lock()
            .expect("not poisoned")
            .insert(key, changes.clone());
        Ok(changes)
    }

    async fn base_rules(&self, pr: &PrRef, base: &str) -> Result<BaseRules> {
        let repo = format!("repos/{}/{}", pr.owner(), pr.repo());
        let what = format!("read the rules of {base}");
        let branch = segment(base);
        // A branch has far fewer rules than fit on a page.
        let path = format!("{repo}/rules/branches/{branch}?per_page=100");
        let rules = self.get_optional::<Vec<BranchRule>>(&path, &what).await;
        let wanted = wanted(readable(rules)?.flatten().unwrap_or_default());
        // Reading the protection of a branch needs admin rights.
        let what = format!("read the protection of {base}");
        let path = format!("{repo}/branches/{branch}/protection/required_status_checks");
        let checks = self.get_optional::<RequiredChecks>(&path, &what).await;
        Ok(wanted.and(readable(checks)?.flatten().unwrap_or_default()))
    }

    async fn behind(&self, pr: &PrRef, base: &str, sha: &str) -> Result<bool> {
        let what = format!("compare {sha} with {base}");
        // Only how far: the commits it lists are left out.
        let path = format!(
            "repos/{}/{}/compare/{}...{sha}?per_page=1",
            pr.owner(),
            pr.repo(),
            segment(base)
        );
        let distance = self.get_optional::<Distance>(&path, &what).await?;
        Ok(distance.is_some_and(|d| d.behind_by > 0))
    }

    async fn commit_checks(&self, pr: &PrRef) -> Result<Vec<Check>> {
        let what = format!("read the checks of the commits of {pr}");
        let variables = json!({
            "owner": pr.owner(),
            "repo": pr.repo(),
            "number": pr.number(),
        });
        let data: CommitChecksData = self.graphql(COMMIT_CHECKS_QUERY, variables, &what).await?;
        // Reading the pull request before already failed if it is gone.
        let commits = data.repository.and_then(|r| r.pull_request);
        Ok(commits
            .into_iter()
            .flat_map(|pull| pull.commits.nodes)
            .flat_map(|PullCommit { commit }| commit.into_checks())
            .collect())
    }

    async fn commits(&self, pr: &PrRef) -> Result<Vec<String>> {
        let path = format!(
            "repos/{}/{}/pulls/{}/commits",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("read the commits of {pr}");
        let commits: Vec<Listed> = self.pages(&path, &what).await?;
        Ok(commits.into_iter().map(|c| c.sha).collect())
    }

    async fn contains(&self, pr: &PrRef, commit: &str, sha: &str) -> Result<bool> {
        let what = format!("compare {commit} with {sha}");
        let url = format!(
            "{}/repos/{}/{}/compare/{}...{}?per_page=1",
            self.api_url,
            pr.owner(),
            pr.repo(),
            segment(sha),
            segment(commit)
        );
        // No such commit, or no history in common.
        let missing = [StatusCode::NOT_FOUND, StatusCode::UNPROCESSABLE_ENTITY];
        let body = self.get(&url, JSON, &missing, &what).await?;
        let distance: Option<Distance> = body.map(|b| parsed(&b, &what)).transpose()?;
        Ok(distance.is_some_and(|d| d.behind_by == 0))
    }

    async fn earlier_heads(&self, pr: &PrRef) -> Result<Vec<String>> {
        let what = format!("read the force pushes of {pr}");
        let mut heads = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let variables = json!({
                "owner": pr.owner(),
                "repo": pr.repo(),
                "number": pr.number(),
                "after": after,
            });
            let data: ForcePushesData = self.graphql(FORCE_PUSHES_QUERY, variables, &what).await?;
            let page = data
                .repository
                .and_then(|r| r.pull_request)
                .with_context(|| format!("{pr} not found"))?
                .timeline_items;
            heads.extend(
                page.nodes
                    .into_iter()
                    .filter_map(|push| push.before_commit.map(|c| c.oid)),
            );
            match page.page_info.end_cursor {
                Some(cursor) if page.page_info.has_next_page => after = Some(cursor),
                _ => return Ok(heads),
            }
        }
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
        let edited = self.edited(pr, "comments").await?;
        Ok(self.ids_of_github_com(
            comments
                .into_iter()
                .map(|c| Comment {
                    id: c.id,
                    author_id: c.user.as_ref().and_then(|u| u.id),
                    author: c.user.map(|u| u.login),
                    edited_by_other: edited.contains(&c.id),
                    body: c.body.unwrap_or_default(),
                    url: c.html_url,
                    created_at: c.created_at,
                    updated_at: c.updated_at.unwrap_or(c.created_at),
                    commit: None,
                })
                .collect(),
        ))
    }

    async fn issue_comments_with(&self, pr: &PrRef, id: u64) -> Result<Vec<Comment>> {
        let shows = |comments: &Vec<Comment>| comments.iter().any(|c| c.id == id);
        read_until(self.pauses, || self.issue_comments(pr), shows).await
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
        let edited = self.edited(pr, "reviews").await?;
        let reviews = reviews
            .into_iter()
            .filter(|r| r.state != "DISMISSED")
            .filter_map(|r| {
                let at = r.submitted_at?;
                Some(Comment {
                    id: r.id,
                    author_id: r.user.as_ref().and_then(|u| u.id),
                    author: r.user.map(|u| u.login),
                    edited_by_other: edited.contains(&r.id),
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

    async fn reply_in_thread(&self, pr: &PrRef, first_comment: u64, body: &str) -> Result<()> {
        let path = format!(
            "repos/{}/{}/pulls/{}/comments/{first_comment}/replies",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("reply to comment {first_comment}");
        let _: Value = self
            .rest(Method::POST, &path, json!({ "body": body }), &what)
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

    async fn post_comment(&self, pr: &PrRef, body: &str) -> Result<u64> {
        #[derive(Deserialize)]
        struct Posted {
            id: u64,
        }
        let path = format!(
            "repos/{}/{}/issues/{}/comments",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("comment on {pr}");
        let posted: Posted = self
            .rest(Method::POST, &path, json!({ "body": body }), &what)
            .await?;
        Ok(posted.id)
    }

    async fn delete_comment(&self, pr: &PrRef, id: u64) -> Result<()> {
        let url = format!(
            "{}/repos/{}/{}/issues/comments/{id}",
            self.api_url,
            pr.owner(),
            pr.repo()
        );
        let what = format!("delete comment {id} on {pr}");
        self.send(self.request(Method::DELETE, &url), &what).await?;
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
        let _: Value = self.rest(Method::POST, &path, body, &what).await?;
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
        let _: Value = self.rest(Method::POST, &path, body, &what).await?;
        Ok(())
    }

    async fn remove_label(&self, pr: &PrRef, label: &str) -> Result<()> {
        let url = format!(
            "{}/repos/{}/{}/issues/{}/labels/{}",
            self.api_url,
            pr.owner(),
            pr.repo(),
            pr.number(),
            segment(label)
        );
        let what = format!("remove the label {label} from {pr}");
        self.send_optional(self.request(Method::DELETE, &url), &what)
            .await?;
        Ok(())
    }

    async fn file_at(&self, pr: &PrRef, path: &str, git_ref: &str) -> Result<Option<String>> {
        let mut url = reqwest::Url::parse(&format!(
            "{}/repos/{}/{}/contents/{path}",
            self.api_url,
            pr.owner(),
            pr.repo()
        ))
        .with_context(|| format!("invalid API URL {}", self.api_url))?;
        url.query_pairs_mut().append_pair("ref", git_ref);
        let what = format!("read {path} of {git_ref}");
        let accept = "application/vnd.github.raw+json";
        let missing = [StatusCode::NOT_FOUND];
        let Some(text) = self.get(url.as_str(), accept, &missing, &what).await? else {
            return Ok(None);
        };
        if text.len() > MAX_FILE_SIZE {
            bail!("{path} of {git_ref} is larger than 1 MiB");
        }
        Ok(Some(text))
    }

    async fn label_added_by(&self, pr: &PrRef, label: &str) -> Result<Option<String>> {
        let path = format!(
            "repos/{}/{}/issues/{}/events",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let events: Vec<IssueEvent> = self
            .pages(&path, &format!("read the events of {pr}"))
            .await?;
        Ok(events
            .into_iter()
            .rfind(|e| e.event == "labeled" && e.label.as_ref().is_some_and(|l| l.name == label))
            .and_then(|e| e.actor)
            .map(|a| a.login))
    }

    async fn may_write(&self, pr: &PrRef, login: &str) -> Result<bool> {
        // The logins of apps end in [bot].
        let user = login.replace('[', "%5B").replace(']', "%5D");
        let path = format!(
            "repos/{}/{}/collaborators/{user}/permission",
            pr.owner(),
            pr.repo()
        );
        let what = format!("read the permission of {login}");
        let permission: Option<Permission> = self.get_optional(&path, &what).await?;
        // Maintainers have `write` here.
        Ok(permission.is_some_and(|p| matches!(p.permission.as_str(), "admin" | "write")))
    }

    async fn open_pulls_at(
        &self,
        pr: &PrRef,
        base: Option<&str>,
        sha: &str,
    ) -> Result<Vec<OpenPull>> {
        // `commits/{sha}/pulls` leaves out pull requests whose head is
        // already on the default branch, so list the open ones instead.
        let filter = base.map(|base| ("base", base));
        let query =
            reqwest::Url::parse_with_params("x:", [("state", "open")].into_iter().chain(filter))?;
        let path = format!(
            "repos/{}/{}/pulls?{}",
            pr.owner(),
            pr.repo(),
            query.query().unwrap_or_default()
        );
        let pulls: Vec<PullOfCommit> = self.pages(&path, "read the open pull requests").await?;
        Ok(pulls
            .into_iter()
            .filter(|p| p.state == "open" && p.head.sha == sha)
            .map(|p| OpenPull {
                number: p.number,
                base: p.base.name,
            })
            .collect())
    }

    async fn statuses(&self, pr: &PrRef, sha: &str) -> Result<Vec<(CommitStatus, Timestamp)>> {
        let path = format!("repos/{}/{}/commits/{sha}/status", pr.owner(), pr.repo());
        let what = format!("read the statuses of {sha}");
        let statuses = self
            .pages_in(&path, &what, |p: CombinedStatus| p.statuses)
            .await?;
        Ok(statuses
            .into_iter()
            .map(|s| {
                let at = s.created_at.unwrap_or(Timestamp::UNIX_EPOCH);
                let status = CommitStatus {
                    state: s.check_state(),
                    context: s.context,
                    description: s.description.unwrap_or_default(),
                    target_url: s.target_url,
                };
                (status, at)
            })
            .collect())
    }

    async fn set_status(&self, pr: &PrRef, sha: &str, status: &CommitStatus) -> Result<()> {
        let path = format!("repos/{}/{}/statuses/{sha}", pr.owner(), pr.repo());
        let what = format!("set the status {} of {sha}", status.context);
        let body = json!({
            "state": status.state.as_str(),
            "context": status.context,
            "description": status.description,
            "target_url": status.target_url,
        });
        let _: Value = self.rest(Method::POST, &path, body, &what).await?;
        Ok(())
    }

    async fn merge_methods(&self, pr: &PrRef) -> Result<Vec<MergeMethod>> {
        let path = format!("repos/{}/{}", pr.owner(), pr.repo());
        let what = format!("read the merge methods of {}/{}", pr.owner(), pr.repo());
        let repo: Repository = self.read(&path, &what).await?;
        Ok(MergeMethod::ALL
            .into_iter()
            .filter(|m| match m {
                MergeMethod::Squash => repo.allow_squash_merge,
                MergeMethod::Merge => repo.allow_merge_commit,
                MergeMethod::Rebase => repo.allow_rebase_merge,
            })
            .collect())
    }

    async fn merge(
        &self,
        pr: &PrRef,
        sha: &str,
        method: MergeMethod,
        message: MergeMessage<'_>,
    ) -> Result<Merged> {
        let path = format!(
            "repos/{}/{}/pulls/{}/merge",
            pr.owner(),
            pr.repo(),
            pr.number()
        );
        let what = format!("merge {pr}");
        let mut body = json!({ "sha": sha, "merge_method": method.as_str() });
        if let Some(subject) = message.subject {
            body["commit_title"] = json!(subject);
        }
        if let Some(text) = message.body {
            body["commit_message"] = json!(text);
        }
        let request = self
            .request(Method::PUT, &format!("{}/{path}", self.api_url))
            .json(&body);
        let response = reach(request, &what).await?;
        // 405: not mergeable or the method is not allowed; 409: the head
        // is no longer `sha`.
        if matches!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::CONFLICT
        ) {
            let status = response.status();
            let body: Value = response.json().await.unwrap_or_default();
            let message = body["message"].as_str().unwrap_or("no message");
            return Ok(Merged::Refused(format!("{status}: {message}")));
        }
        let merged: MergeAnswer = accepted(response, &what)
            .await?
            .json()
            .await
            .with_context(|| format!("unexpected answer from GitHub to {what}"))?;
        Ok(Merged::Done(merged.sha))
    }

    fn listen(&self, pr: &PrRef) -> Listener {
        events::listen(self, pr)
    }
}

/// The merge methods a repository allows.
#[derive(Deserialize)]
struct Repository {
    #[serde(default)]
    allow_squash_merge: bool,
    #[serde(default)]
    allow_merge_commit: bool,
    #[serde(default)]
    allow_rebase_merge: bool,
}

#[derive(Deserialize)]
struct MergeAnswer {
    sha: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_branch_as_one_segment() {
        assert_eq!(segment("main"), "main");
        assert_eq!(
            segment("release/1.x#2?a b%"),
            "release%2F1.x%232%3Fa%20b%25"
        );
        assert_eq!(segment("ä"), "%C3%A4");
    }

    #[test]
    fn tells_changes_only_where_it_knows_them() {
        let changes =
            |files: Value| changes_of(serde_json::from_value(json!({ "files": files })).unwrap());
        // A binary file changed: what it was is unknown.
        assert_eq!(
            changes(json!([{ "filename": "a.png", "status": "modified", "sha": "b1" }])),
            None
        );
        assert_eq!(
            changes(json!([{ "filename": "a", "status": "added" }])),
            None
        );
        // A name can't pass for a line of the patch.
        let one = changes(json!([{ "filename": "a\n+x", "status": "added", "sha": "s" }]));
        let two = changes(json!([{ "filename": "a", "status": "added", "patch": "+x\ns" }]));
        assert_ne!(one, two);
        assert!(one.is_some() && two.is_some());
    }

    #[test]
    fn drops_the_line_numbers_of_hunks() {
        assert_eq!(without_line_numbers("@@ -1,2 +3,4 @@ fn f"), "@@ fn f");
        assert_eq!(without_line_numbers("@@ -1 +1 @@"), "@@");
        // Not a hunk header.
        assert_eq!(without_line_numbers("+@@ -1 +1 @@"), "+@@ -1 +1 @@");
        assert_eq!(without_line_numbers("@@ broken"), "@@ broken");
    }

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
