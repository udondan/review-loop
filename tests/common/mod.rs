//! A fake GitHub that serves the recorded fixtures, and a configuration that
//! points `rlp` at it.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use clap::Parser;
use review_loop::cli::{self, Cli, Env};
use review_loop::store::Store;
use serde_json::{Value, json};
use tempfile::TempDir;
use wiremock::matchers::{
    body_partial_json, body_string_contains, method, path, path_regex, query_param,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub fn fixture_dir(pr: &str) -> PathBuf {
    let key = pr.replace(['/', '#'], "__").to_lowercase();
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/github")
        .join(key)
}

pub fn fixture(pr: &str, name: &str) -> Value {
    let file = fixture_dir(pr).join(name);
    serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap()
}

/// The owner, repository and number of `owner/repo#n`.
pub fn parts(pr: &str) -> (String, String, u64) {
    let (repo, number) = pr.split_once('#').unwrap();
    let (owner, repo) = repo.split_once('/').unwrap();
    (owner.into(), repo.into(), number.parse().unwrap())
}

/// One page of review threads, as the GraphQL API answers.
pub fn threads_page(nodes: &Value, next: Option<&str>) -> Value {
    json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
        "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next },
        "nodes": nodes,
    } } } } })
}

/// Who changed the comments on the conversation and the reviews, as the
/// GraphQL API answers: `edited` lists the IDs that someone other than their
/// author changed last.
pub async fn serve_editors(server: &MockServer, comments: &[u64], reviews: &[u64]) {
    for (connection, edited) in [("comments", comments), ("reviews", reviews)] {
        let nodes: Vec<Value> = edited
            .iter()
            .map(|id| {
                json!({
                    "databaseId": id,
                    "author": { "login": "a-bot", "databaseId": 1 },
                    "editor": { "login": "someone", "databaseId": 2 },
                })
            })
            .collect();
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("query Editors"))
            .and(body_string_contains("editor { ...actor }"))
            .and(body_string_contains(format!("{connection}(first")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
                "repository": { "pullRequest": { connection: {
                    "pageInfo": { "hasNextPage": false, "endCursor": null },
                    "nodes": nodes,
                } } }
            } })))
            .mount(server)
            .await;
    }
}

/// Serves the review threads, reviews, conversation comments and checks of a
/// recorded pull request, with `head` as its head.
pub async fn serve_fixture(server: &MockServer, pr: &str) {
    let (owner, repo, number) = parts(pr);
    serve_editors(server, &[], &[]).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .and(body_partial_json(json!({ "variables": {
            "owner": owner, "repo": repo, "number": number,
        } })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(threads_page(&fixture(pr, "threads.json"), None)),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/repos/{owner}/{repo}/issues/{number}/comments"
        )))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(pr, "issue_comments.json")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/repos/{owner}/{repo}/pulls/{number}/reviews"
        )))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(pr, "reviews.json")))
        .mount(server)
        .await;
    for (name, body) in [
        ("check-runs", fixture(pr, "checks.json")),
        ("status", json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/{owner}/{repo}/commits/head/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
}

/// A store and a configuration in a temporary directory, with GitHub at
/// `api_url`.
pub struct Setup {
    pub dir: TempDir,
}

impl Setup {
    pub fn new(api_url: &str) -> Self {
        let dir = TempDir::new().unwrap();
        let config = format!(
            "store.dir = {:?}\nforge.github.api_url = {api_url:?}\nforge.github.token_command = []\nforge.github.events_command = []\n",
            dir.path().join("store")
        );
        fs::write(dir.path().join("config.toml"), config).unwrap();
        Self { dir }
    }

    pub fn store(&self) -> Store {
        Store::new(self.dir.path().join("store"))
    }

    pub fn env(&self) -> Env {
        Env {
            cwd: self.dir.path().to_path_buf(),
            user_config: None,
            token: Some("test-token".into()),
            request_token: None,
            session: None,
            cmux: None,
            // No CLI of an agent is on this PATH; tests of `rlp plugin` put fakes there.
            data_dir: Some(self.dir.path().join("data")),
            path: self.dir.path().join("bin").into(),
            agent_timeout: review_loop::cli::AGENT_TIMEOUT,
            retry_pauses: &[],
            heal: true,
        }
    }

    /// Runs `rlp` with `args` and returns what it printed.
    pub async fn run(&self, args: &[&str]) -> anyhow::Result<String> {
        let (result, out) = self.run_out(args).await;
        result.map(|()| out)
    }

    /// Runs `rlp` with `args` and returns its result and what it printed,
    /// also on an error.
    pub async fn run_out(&self, args: &[&str]) -> (anyhow::Result<()>, String) {
        let config = self.dir.path().join("config.toml");
        let mut cli_args = vec!["rlp", "--config", config.to_str().unwrap()];
        cli_args.extend_from_slice(args);
        let mut out = Vec::new();
        let result = match Cli::try_parse_from(cli_args) {
            Ok(cli) => cli::execute(&cli, &self.env(), &mut out).await,
            Err(err) => Err(err.into()),
        };
        (result, String::from_utf8(out).unwrap())
    }

    /// Adds `text` to the configuration.
    pub fn configure(&self, text: &str) {
        let file = self.dir.path().join("config.toml");
        let config = fs::read_to_string(&file).unwrap();
        fs::write(file, config + text).unwrap();
    }
}

/// Serves a base `main` that wants branches up to date, and a head two
/// commits behind it.
pub async fn serve_behind(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/rules/branches/main"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "type": "required_status_checks",
              "parameters": { "strict_required_status_checks_policy": true } },
        ])))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/repos/octo/repo/compare/main\.\.\.[^/]+$"))
        .and(query_param("per_page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "behind_by": 2 })))
        .mount(server)
        .await;
}
