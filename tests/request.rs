//! `request` against a fake GitHub.

mod common;

use std::fs::OpenOptions;
use std::io::Write;

use common::{Setup, serve_editors, threads_page};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "abc123def";

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#c{id}")
}

fn comment(id: u64, login: &str, body: &str, at: &str) -> Value {
    json!({ "id": id, "user": { "login": login }, "body": body, "html_url": url(id),
            "created_at": at })
}

/// Bots for every mode of `request`, on top of the built-in ones.
const BOTS: &str = r#"
bots.lab = { logins = ["lab[bot]"], request = { mode = "label", label = "review" } }
bots.lab2 = { logins = ["lab2[bot]"], request = { mode = "label", label = "second" } }
bots.mute = { logins = ["mute[bot]"], request = { mode = "off" } }
bots.rev = { logins = ["rev[bot]"], request = { mode = "reviewer", reviewer = "rev[bot]" } }
bots.rev2 = { logins = ["rev2[bot]"], request = { mode = "reviewer", reviewer = "rev2[bot]" } }
bots.big = { logins = ["big[bot]"], request = { mode = "comment", comment = "@big review" }, outcome = [{ in = "issue_comments", when = { body_regex = "too large" }, state = "declined" }] }
bots.busy = { logins = ["busy[bot]"], request = { mode = "comment", comment = "@busy review" }, outcome = [{ in = "issue_comments", when = { body_regex = "all good" }, state = "clean" }], working = [{ in = "issue_comments", when = { body_regex = "under way" } }] }
"#;

/// A moment a few minutes ago.
fn recent() -> String {
    (jiff::Timestamp::now() - jiff::SignedDuration::from_mins(5)).to_string()
}

/// Serves a pull request; each kind of request is expected `asks` times.
/// The bot coderabbit was asked at `asked`.
async fn serve(asks: u64, asked: &str) -> MockServer {
    let server = MockServer::start().await;
    let pull = json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "labels": [{ "name": "Review" }],
                       "requested_reviewers": [{ "login": "rev" }, { "login": "Copilot" }] });
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "commit": { "committer": { "date": "2026-12-11T12:00:00Z" } } }),
        ))
        .mount(&server)
        .await;
    serve_editors(&server, &[], &[]).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&json!([]), None)))
        .mount(&server)
        .await;
    let early = "2026-12-11T11:00:00Z";
    let late = "2026-12-11T12:05:00Z";
    let comments = json!([
        // Asked before the head, so it is asked again.
        comment(1, "user-1", "@codex review", early),
        comment(
            2,
            "chatgpt-codex-connector[bot]",
            "Codex usage limits have been reached",
            early
        ),
        comment(3, "user-1", " @CodeRabbitAI review\n", asked),
        comment(4, "coderabbitai[bot]", "summary", early),
        comment(5, "cubic-dev-ai[bot]", "summary", early),
        comment(6, "lab[bot]", "hi", early),
        comment(7, "lab2[bot]", "hi", early),
        comment(8, "mute[bot]", "hi", early),
        comment(9, "rev[bot]", "hi", early),
        comment(10, "rev2[bot]", "hi", early),
        comment(12, "copilot-pull-request-reviewer[bot]", "hi", early),
        comment(11, "big[bot]", "This pull request is too large.", late),
        comment(13, "busy[bot]", "A review is under way.", asked),
    ]);
    let reviews = json!([{ "id": 20, "user": { "login": "sourcery-ai[bot]" },
        "body": "Hey - I've found 1 issue", "html_url": url(20),
        "submitted_at": late, "commit_id": HEAD, "state": "COMMENTED" }]);
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", comments),
        ("pulls/7/reviews", reviews),
        (&check_runs, json!({ "check_runs": [] })),
        (&status, json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    for (name, body) in [
        ("issues/7/comments", json!({ "body": "@codex review" })),
        (
            "pulls/7/requested_reviewers",
            json!({ "reviewers": ["rev2[bot]"] }),
        ),
        ("issues/7/labels", json!({ "labels": ["second"] })),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
            .expect(asks)
            .mount(&server)
            .await;
    }
    server
}

fn setup(server: &MockServer) -> Setup {
    let setup = Setup::new(&server.uri());
    OpenOptions::new()
        .append(true)
        .open(setup.dir.path().join("config.toml"))
        .unwrap()
        .write_all(BOTS.as_bytes())
        .unwrap();
    setup
}

/// Each bot that took part is asked the way it is configured, unless it
/// reviews by itself, is done with the head, is reviewing it or was asked
/// since.
#[tokio::test]
async fn asks_the_bots_that_took_part() {
    let server = serve(1, &recent()).await;
    let setup = setup(&server);
    let expected = |verb: &str| {
        format!(
            "SKIPPED big declined\n\
             SKIPPED busy reviewing\n\
             SKIPPED coderabbit requested\n\
             {verb} codex comment @codex review\n\
             SKIPPED copilot requested\n\
             SKIPPED cubic reviews by itself\n\
             SKIPPED lab requested\n\
             {verb} lab2 label second\n\
             SKIPPED mute off\n\
             SKIPPED rev requested\n\
             {verb} rev2 reviewer rev2[bot]\n\
             SKIPPED sourcery done\n"
        )
    };
    let dry = setup
        .run(&["request", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    assert_eq!(dry, expected("WOULD_REQUEST"));
    let done = setup.run(&["request", "octo/repo#7"]).await.unwrap();
    assert_eq!(done, expected("REQUESTED"));
}

/// A bot configured as required is asked, even if it did not take part yet.
#[tokio::test]
async fn asks_the_required_bots() {
    let server = serve(0, &recent()).await;
    let setup = setup(&server);
    setup.configure("bots.gemini.ready.required = true\n");
    let out = setup
        .run(&["request", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    assert!(
        out.contains("\nWOULD_REQUEST gemini comment /gemini review\n"),
        "{out}"
    );
}

/// `--bot` names the bots, also ones that did not take part yet.
#[tokio::test]
async fn asks_the_named_bots() {
    let server = serve(0, &recent()).await;
    let setup = setup(&server);
    let json = setup
        .run(&[
            "--json",
            "request",
            "octo/repo#7",
            "--bot",
            "gemini,mute,gemini",
            "--dry-run",
        ])
        .await
        .unwrap();
    let lines: Vec<Value> = json
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            json!({ "bot": "gemini", "result": "would_request", "detail": "comment /gemini review" }),
            json!({ "bot": "mute", "result": "skipped", "detail": "off" }),
        ]
    );
    let err = setup
        .run(&["request", "octo/repo#7", "--bot", "nobody"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "unknown bot nobody");
}

/// Without `--bot`, the active bots of the checkout are asked: here those
/// in the file of its git directory.
#[tokio::test]
async fn asks_the_active_bots() {
    let server = serve(0, &recent()).await;
    let setup = setup(&server);
    let git = setup.dir.path().join(".git");
    std::fs::create_dir(&git).unwrap();
    std::fs::write(
        git.join("config"),
        "[remote \"origin\"]\n\turl = git@github.com:octo/repo.git\n",
    )
    .unwrap();
    std::fs::write(git.join("review-loop.toml"), "ready.bots = [\"gemini\"]\n").unwrap();
    let out = setup
        .run(&["request", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    assert_eq!(out, "WOULD_REQUEST gemini comment /gemini review\n");
}

/// A bot asked with a comment that has no result for the head yet is asked
/// again after `request.retry_secs`, unless it is 0; so is a bot that shows
/// no sign of its review since.
#[tokio::test]
async fn asks_again_after_the_retry() {
    let server = serve(0, "2026-12-11T12:05:00Z").await;
    let setup = setup(&server);
    let args = [
        "request",
        "octo/repo#7",
        "--bot",
        "busy,coderabbit",
        "--dry-run",
    ];
    let out = setup.run(&args).await.unwrap();
    assert_eq!(
        out,
        "WOULD_REQUEST busy comment @busy review\n\
         WOULD_REQUEST coderabbit comment @coderabbitai review\n"
    );
    setup.configure("request.retry_secs = 0\n");
    let out = setup.run(&args).await.unwrap();
    assert_eq!(
        out,
        "SKIPPED busy reviewing\nSKIPPED coderabbit requested\n"
    );
}

/// With `--again`, a bot is asked although it was asked for the head or
/// shows a review under way; not one that is done with it, declined or has
/// its label already.
#[tokio::test]
async fn asks_again_when_told() {
    let server = serve(0, &recent()).await;
    let setup = setup(&server);
    let mut args = vec![
        "request",
        "octo/repo#7",
        "--bot",
        "big,busy,coderabbit,lab,rev,sourcery",
        "--dry-run",
    ];
    let before = setup.run(&args).await.unwrap();
    assert_eq!(
        before,
        "SKIPPED big declined\n\
         SKIPPED busy reviewing\n\
         SKIPPED coderabbit requested\n\
         SKIPPED lab requested\n\
         SKIPPED rev requested\n\
         SKIPPED sourcery done\n"
    );
    args.push("--again");
    let again = setup.run(&args).await.unwrap();
    assert_eq!(
        again,
        "SKIPPED big declined\n\
         WOULD_REQUEST busy comment @busy review\n\
         WOULD_REQUEST coderabbit comment @coderabbitai review\n\
         SKIPPED lab requested\n\
         WOULD_REQUEST rev reviewer rev[bot]\n\
         SKIPPED sourcery done\n"
    );
}

/// A bot with as many reviews of the pull request as its `max_reviews` is
/// not asked again; one with fewer is.
#[tokio::test]
async fn skips_a_bot_at_its_limit() {
    let server = serve(0, &recent()).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("checkSuites"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "commits": { "nodes": [] } } }
        } })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("HEAD_REF_FORCE_PUSHED_EVENT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "timelineItems": {
                "pageInfo": { "hasNextPage": false, "endCursor": null },
                "nodes": [],
            } } }
        } })))
        .mount(&server)
        .await;
    let setup = setup(&server);
    setup.configure("bots.codex.ready.max_reviews = 2\n");
    let args = [
        "request",
        "octo/repo#7",
        "--bot",
        "codex,sourcery",
        "--max-reviews",
        "sourcery=1",
        "--dry-run",
    ];
    let out = setup.run(&args).await.unwrap();
    assert_eq!(
        out,
        "WOULD_REQUEST codex comment @codex review\nSKIPPED sourcery max_reviews\n"
    );
    let err = setup
        .run(&["request", "octo/repo#7", "--max-reviews", "nobody=1"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "unknown bot nobody");
}
