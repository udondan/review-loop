//! The built-in bot adapters against the comments of real pull requests,
//! read through the GitHub client.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use common::{fixture, serve_fixture};
use review_loop::bots::{Bots, CommentKind};
use review_loop::config::{Config, UserFile};
use review_loop::forge::Forge;
use review_loop::forge::github::GitHub;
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
    let server = MockServer::start().await;
    let github = GitHub::new(&server.uri(), "token".into()).unwrap();
    let manifest = manifest();
    assert!(!manifest.pr.is_empty());
    for source in &manifest.pr {
        serve_fixture(&server, &source.pr).await;
        let pr: PrRef = source.pr.parse().unwrap();
        let threads = github.review_threads(&pr).await.unwrap();
        let comments = github.issue_comments(&pr).await.unwrap();

        let mut seen = BTreeSet::new();
        let mut identify = |login: Option<&str>| {
            let bot = login.and_then(|l| bots.identify(l));
            if let Some((name, _)) = bot {
                seen.insert(name.to_owned());
            }
            bot
        };
        for thread in &threads {
            identify(thread.comments[0].author.as_deref());
        }
        let mut findings = Vec::new();
        for comment in &comments {
            if let Some((_, spec)) = identify(comment.author.as_deref())
                && spec.classify_issue_comment(&comment.body) == CommentKind::Finding
            {
                findings.push(comment.id);
            }
        }
        let reviews = fixture(&source.pr, "reviews.json");
        for review in reviews.as_array().unwrap() {
            identify(review["user"]["login"].as_str());
        }

        assert_eq!(findings, source.findings, "{}: findings", source.pr);
        for bot in &source.bots {
            assert!(seen.contains(bot), "{}: {bot} not recognized", source.pr);
        }
    }
}
