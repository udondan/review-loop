//! The built-in bot adapters against the comments of real pull requests,
//! read through the GitHub client.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use common::serve_fixture;
use review_loop::bots::{Bots, CommentKind, Place, ReportedIn};
use review_loop::config::{Config, UserFile};
use review_loop::forge::github::GitHub;
use review_loop::forge::{Comment, Forge};
use review_loop::pr_ref::PrRef;
use serde::Deserialize;
use wiremock::MockServer;

#[derive(Deserialize)]
struct Manifest {
    pr: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    pr: String,
    bots: Vec<String>,
    #[serde(default)]
    findings: Vec<u64>,
    #[serde(default)]
    parts: BTreeMap<String, usize>,
    /// The comments, reviews and checks that report a result, with its state.
    #[serde(default)]
    results: BTreeMap<String, String>,
    /// The comments and running checks that show a review under way.
    #[serde(default)]
    working: Vec<u64>,
}

fn manifest() -> Manifest {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sources.toml");
    toml::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

#[tokio::test]
async fn adapters_read_real_comments() {
    let dir = tempfile::TempDir::new().unwrap();
    let config = Config::load(UserFile::Default(None), dir.path()).unwrap();
    let bots = Bots::new(&config.bots);
    let manifest = manifest();
    assert!(!manifest.pr.is_empty());
    for source in &manifest.pr {
        // A server for each, as the checks of each are served at the same path.
        let server = MockServer::start().await;
        let github = GitHub::new(&server.uri(), "token".into()).unwrap();
        serve_fixture(&server, &source.pr).await;
        let pr: PrRef = source.pr.parse().unwrap();
        let threads = github.review_threads(&pr).await.unwrap();
        let comments = github.issue_comments(&pr).await.unwrap();

        let mut seen = BTreeSet::new();
        let mut identify = |comment: &Comment| {
            let bot = bots.author(comment);
            if let Some((name, _)) = bot {
                seen.insert(name.to_owned());
            }
            bot
        };
        for thread in &threads {
            identify(&thread.comments[0]);
        }
        let mut findings = Vec::new();
        let mut parts = BTreeMap::new();
        let mut results = BTreeMap::new();
        let mut working = Vec::new();
        for comment in &comments {
            if let Some((_, spec)) = identify(comment) {
                if spec.is_working(ReportedIn::IssueComments, &comment.body) {
                    working.push(comment.id);
                }
                if spec.classify_issue_comment(&comment.body) == CommentKind::Finding {
                    findings.push(comment.id);
                }
                let found = spec.parts(Place::IssueComments, &comment.body);
                if !found.is_empty() {
                    parts.insert(comment.id.to_string(), found.len());
                }
                if let Some(verdict) = spec.verdict(ReportedIn::IssueComments, &comment.body) {
                    results.insert(comment.id.to_string(), verdict.state.as_str().to_owned());
                }
            }
        }
        for review in &github.reviews(&pr).await.unwrap() {
            if let Some((_, spec)) = identify(review) {
                let found = spec.parts(Place::Reviews, &review.body);
                if !found.is_empty() {
                    parts.insert(review.id.to_string(), found.len());
                }
                if let Some(verdict) = spec.verdict(ReportedIn::Reviews, &review.body) {
                    results.insert(review.id.to_string(), verdict.state.as_str().to_owned());
                }
            }
        }
        for check in github.checks(&pr, "head").await.unwrap() {
            if let Some(running) = &check.running
                && let Some((_, spec)) = identify(running)
                && spec.is_working(ReportedIn::Checks, &running.body)
            {
                working.push(running.id);
            }
            if let Some(report) = &check.report
                && let Some((_, spec)) = identify(report)
                && let Some(verdict) = spec.verdict(ReportedIn::Checks, &report.body)
            {
                results.insert(report.id.to_string(), verdict.state.as_str().to_owned());
            }
        }

        assert_eq!(findings, source.findings, "{}: findings", source.pr);
        assert_eq!(parts, source.parts, "{}: parts", source.pr);
        assert_eq!(results, source.results, "{}: results", source.pr);
        assert_eq!(working, source.working, "{}: working", source.pr);
        for bot in &source.bots {
            assert!(seen.contains(bot), "{}: {bot} not recognized", source.pr);
        }
    }
}
