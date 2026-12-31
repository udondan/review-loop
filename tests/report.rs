//! `report` against a fake GitHub.

mod common;

use common::{Setup, serve_editors, threads_page};
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, VERSION};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PR: &str = "octo/repo#7";
const CODEX: &str = "chatgpt-codex-connector[bot]";

fn thread(id: u64, resolved: bool, login: &str) -> Value {
    json!({ "id": format!("T{id}"), "isResolved": resolved, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": [{
        "databaseId": id, "author": { "login": login }, "body": "finding",
        "url": format!("https://github.com/octo/repo/pull/7#r{id}"),
        "createdAt": "2026-12-11T12:00:00Z", "originalCommit": { "oid": "abc" },
    }] } })
}

fn entry(id: &str, kind: Kind, same_as: Option<&str>, rule: Option<&str>) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind,
        bot: Some("codex".into()),
        author: CODEX.into(),
        url: format!("u{id}"),
        path: Some("src/lib.rs".into()),
        line: Some(1),
        commit: None,
        finding: "finding".into(),
        reason: (kind == Kind::Rejected).then(|| format!("Reason {id}.")),
        fixed_sha: (kind == Kind::Fixed).then(|| "abc1234".into()),
        same_as: same_as.map(Into::into),
        rule: rule.map(Into::into),
        at: "2026-12-11T12:00:00Z".parse().unwrap(),
    }
}

async fn serve(pull: Value) -> MockServer {
    let server = MockServer::start().await;
    serve_editors(&server, &[], &[]).await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull))
        .mount(&server)
        .await;
    // 1 to 4 are recorded (3 still open); 5 is open, 6 resolved, 7 not of a bot.
    let threads = json!([
        thread(1, true, CODEX),
        thread(3, false, CODEX),
        thread(5, false, CODEX),
        thread(6, true, CODEX),
        thread(7, false, "user-1"),
    ]);
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&threads, None)))
        .mount(&server)
        .await;
    for name in ["issues/7/comments", "pulls/7/reviews"] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
    }
    server
}

fn fill(setup: &Setup) {
    let pr: PrRef = PR.parse().unwrap();
    let store = setup.store();
    for e in [
        entry("1", Kind::Rejected, None, None),
        entry("2", Kind::Rejected, Some("1"), None),
        entry("3", Kind::Fixed, None, None),
        entry("4", Kind::Rejected, None, Some("tests")),
    ] {
        store.append(&pr, &e).unwrap();
    }
}

#[tokio::test]
async fn reports_how_findings_were_handled() {
    let server = serve(json!({
        "head": { "sha": "abc" }, "base": { "ref": "main" }, "state": "closed", "merged": true,
        "merge_commit_sha": "f00d", "html_url": "https://github.com/octo/repo/pull/7",
        "labels": [{ "name": "rlp:sourcery:off" }, { "name": "bug" }],
    }))
    .await;
    let setup = Setup::new(&server.uri());
    fill(&setup);
    let out = setup.run(&["report", PR]).await.unwrap();
    assert_eq!(
        out,
        "PR https://github.com/octo/repo/pull/7 merged f00d\n\
         REJECTED 1 src/lib.rs:1 Reason 1.\n\
         REPEAT 2 src/lib.rs:1 same as 1: Reason 1.\n\
         FIXED 3 src/lib.rs:1 abc1234\n\
         RULE 4 src/lib.rs:1 rule tests: Reason 4.\n\
         OPEN 5 codex src/lib.rs:5 https://github.com/octo/repo/pull/7#r5\n\
         WAIVED sourcery\n\
         TOTAL 1 fixed, 1 rejected, 1 repeat, 1 rule, 1 open\n"
    );
    let out = setup.run(&["--json", "report", PR]).await.unwrap();
    let report: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["state"], "merged");
    assert_eq!(report["merged"], "f00d");
    assert_eq!(report["waived"], json!(["sourcery"]));
    assert_eq!(report["entries"].as_array().unwrap().len(), 4);
    assert_eq!(
        report["open"],
        json!([{ "id": "5", "bot": "codex", "path": "src/lib.rs", "line": 5,
                 "url": "https://github.com/octo/repo/pull/7#r5" }])
    );
    assert_eq!(
        report["counts"],
        json!({ "fixed": 1, "rejected": 1, "repeat": 1, "rule": 1, "open": 1 })
    );
}

#[tokio::test]
async fn reports_open_and_closed_pull_requests() {
    for (state, line) in [
        ("open", "PR octo/repo#7 open"),
        ("closed", "PR octo/repo#7 closed"),
    ] {
        let server =
            serve(json!({ "head": { "sha": "abc" }, "base": { "ref": "main" }, "state": state }))
                .await;
        let setup = Setup::new(&server.uri());
        let out = setup.run(&["report", PR]).await.unwrap();
        assert_eq!(
            out,
            format!(
                "{line}\n\
                 OPEN 3 codex src/lib.rs:3 https://github.com/octo/repo/pull/7#r3\n\
                 OPEN 5 codex src/lib.rs:5 https://github.com/octo/repo/pull/7#r5\n\
                 TOTAL 0 fixed, 0 rejected, 0 repeat, 0 rule, 2 open\n"
            )
        );
        // `--max-age` takes what it read of an open pull request from the
        // store, without asking GitHub; of a closed one the store keeps
        // only its state.
        server.reset().await;
        let kept = setup.run(&["report", PR, "--max-age", "600"]).await;
        assert_eq!(kept.is_ok(), state == "open", "{kept:?}");
        if state == "open" {
            assert_eq!(kept.unwrap(), out);
        }
    }
}

/// A bot waived for pull requests from forks is named with the reason.
#[tokio::test]
async fn reports_bots_waived_for_forks() {
    let fork = json!({
        "head": { "sha": "abc", "repo": { "full_name": "fork/repo" } },
        "base": { "ref": "main", "repo": { "full_name": "octo/repo" } }, "state": "open",
    });
    let server = serve(fork).await;
    let setup = Setup::new(&server.uri());
    let config = setup.dir.path().join("config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[bots.claude.ready]\nwaive_forks = true\n");
    std::fs::write(&config, text).unwrap();
    let out = setup.run(&["report", PR]).await.unwrap();
    assert!(out.contains("WAIVED claude fork\nTOTAL"), "{out}");
    let out = setup.run(&["--json", "report", PR]).await.unwrap();
    let report: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["forks"], json!(["claude"]));
}

/// Your configuration may waive every bot for an author; a checkout's
/// `ready` is left out, as only that of the base branch counts.
#[tokio::test]
async fn reports_why_every_bot_is_waived() {
    let server = serve(json!({
        "head": { "sha": "abc" }, "base": { "ref": "main" }, "state": "open",
        "user": { "login": "Renovate[bot]" },
    }))
    .await;
    let setup = Setup::new(&server.uri());
    let dir = setup.dir.path();
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join(".github")).unwrap();
    std::fs::write(
        dir.join(".github/review-loop.toml"),
        "ready.waive_authors = [\"renovate[bot]\"]\nbots.codex.ready.required = true\n",
    )
    .unwrap();
    let out = setup.run(&["report", PR]).await.unwrap();
    assert!(!out.contains("WAIVED"), "{out}");

    let config = dir.join("config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("ready.waive_authors = [\"renovate[bot]\"]\n");
    std::fs::write(&config, text).unwrap();
    let out = setup.run(&["report", PR]).await.unwrap();
    assert!(
        out.contains("WAIVED all author Renovate[bot]\nTOTAL"),
        "{out}"
    );
    let out = setup.run(&["--json", "report", PR]).await.unwrap();
    let report: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["waiver"], "author Renovate[bot]");
}
