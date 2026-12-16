//! `merge` against a fake GitHub.

mod common;

use common::{Setup, serve_editors, threads_page};
use review_loop::cli::NotMerged;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "abc123def";
const MERGE: &str = "/repos/octo/repo/pulls/7/merge";

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#c{id}")
}

/// The pull request: Codex found nothing in the head and every check
/// passed, so it is ready unless `mergeable` says otherwise.
async fn serve(mergeable: Value) -> MockServer {
    serve_pull(mergeable, "open").await
}

async fn serve_pull(mergeable: Value, state: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "labels": [],
                    "mergeable": mergeable, "state": state }),
        ))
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
    let comments = json!([{ "id": 12, "user": { "login": "chatgpt-codex-connector[bot]" },
        "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
        "html_url": url(12), "created_at": "2026-12-11T12:30:00Z" }]);
    let runs = json!({ "check_runs": [{ "name": "build", "status": "completed",
        "conclusion": "success", "html_url": "https://github.com/octo/repo/runs/1" }] });
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", comments),
        ("pulls/7/reviews", json!([])),
        (&check_runs, runs),
        (&status, json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    server
}

/// The repository allows these methods.
async fn allow(server: &MockServer, squash: bool, merge: bool, rebase: bool) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "allow_squash_merge": squash, "allow_merge_commit": merge,
            "allow_rebase_merge": rebase,
        })))
        .mount(server)
        .await;
}

/// GitHub answers a merge with `body` exactly like `expected` with `answer`.
async fn answer(server: &MockServer, expected: Value, status: u16, answer: Value) {
    Mock::given(method("PUT"))
        .and(path(MERGE))
        .and(body_json(expected))
        .respond_with(ResponseTemplate::new(status).set_body_json(answer))
        .expect(1)
        .mount(server)
        .await;
}

const READY: &str = "HEAD abc123def\n\
     BOT codex ready clean 1/1 https://github.com/octo/repo/pull/7#c12\n\
     READY\n";

/// Without a method, the first one the repository allows.
#[tokio::test]
async fn merges_the_checked_head() {
    let server = serve(json!(true)).await;
    allow(&server, false, true, true).await;
    answer(
        &server,
        json!({ "sha": HEAD, "merge_method": "merge" }),
        200,
        json!({ "sha": "f00d", "merged": true }),
    )
    .await;
    let setup = Setup::new(&server.uri());
    setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    let pr: review_loop::pr_ref::PrRef = "octo/repo#7".parse().unwrap();
    let hour = std::time::Duration::from_secs(3600);
    assert!(setup.store().saved::<Value>(&pr, "ready", hour).is_some());
    let text = setup.run(&["merge", "octo/repo#7"]).await.unwrap();
    assert_eq!(text, format!("{READY}MERGED merge f00d\n"));
    // What `ready` kept is over.
    assert_eq!(setup.store().saved::<Value>(&pr, "ready", hour), None);
}

/// The method and the message of the merge commit.
#[tokio::test]
async fn merges_with_a_method_and_a_message() {
    let server = serve(json!(true)).await;
    answer(
        &server,
        json!({ "sha": HEAD, "merge_method": "squash",
                "commit_title": "feat: all of it (#7)", "commit_message": "Details\n" }),
        200,
        json!({ "sha": "f00d" }),
    )
    .await;
    let setup = Setup::new(&server.uri());
    let body = setup.dir.path().join("body.txt");
    std::fs::write(&body, "Details\n").unwrap();
    let args = [
        "merge",
        "octo/repo#7",
        "--method",
        "squash",
        "--subject",
        "feat: all of it (#7)",
        "--body-file",
        body.to_str().unwrap(),
        "--json",
    ];
    let text = setup.run(&args).await.unwrap();
    let merge: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(merge["outcome"], "merged", "{merge}");
    assert_eq!(merge["method"], "squash", "{merge}");
    assert_eq!(merge["sha"], "f00d", "{merge}");
    assert_eq!(merge["readiness"]["ready"], true, "{merge}");
}

/// The configuration chooses the method; a dry run merges nothing.
#[tokio::test]
async fn a_dry_run_merges_nothing() {
    let server = serve(json!(true)).await;
    // Auto would take squash.
    allow(&server, true, false, true).await;
    let setup = Setup::new(&server.uri());
    setup.configure("merge.method = \"rebase\"\n");
    let text = setup
        .run(&["merge", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    assert_eq!(text, format!("{READY}WOULD_MERGE rebase {HEAD}\n"));
    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().all(|r| r.method.as_str() != "PUT"));
}

#[tokio::test]
async fn merges_nothing_that_is_not_ready() {
    let server = serve(json!(false)).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["merge", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotMerged>());
    assert!(
        text.ends_with("CONFLICT\nNOT_READY\nNOT_MERGED not ready\n"),
        "{text}"
    );
    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().all(|r| r.method.as_str() != "PUT"));
}

/// GitHub refuses, for example because someone pushed in between.
#[tokio::test]
async fn reports_a_refusal() {
    let server = serve(json!(null)).await;
    answer(
        &server,
        json!({ "sha": HEAD, "merge_method": "rebase" }),
        409,
        json!({ "message": "Head branch was modified. Review and try the merge again." }),
    )
    .await;
    let setup = Setup::new(&server.uri());
    let args = ["merge", "octo/repo#7", "--method", "rebase"];
    let (result, text) = setup.run_out(&args).await;
    let error = result.unwrap_err();
    assert!(error.is::<NotMerged>());
    assert_eq!(error.to_string(), "the pull request was not merged");
    assert_eq!(
        text,
        format!(
            "{READY}NOT_MERGED 409 Conflict: Head branch was modified. \
             Review and try the merge again.\n"
        )
    );
}

#[tokio::test]
async fn fails_without_a_method() {
    let server = serve(json!(true)).await;
    allow(&server, false, false, false).await;
    let setup = Setup::new(&server.uri());
    let error = setup.run(&["merge", "octo/repo#7"]).await.unwrap_err();
    assert!(error.to_string().contains("no merge method"), "{error:#}");
}

#[tokio::test]
async fn rejects_an_unknown_method() {
    let server = serve(json!(true)).await;
    let setup = Setup::new(&server.uri());
    let args = ["merge", "octo/repo#7", "--method", "octopus"];
    let error = setup.run(&args).await.unwrap_err();
    assert!(
        error.to_string().contains("unknown merge method"),
        "{error:#}"
    );
}

#[tokio::test]
async fn fails_on_an_unexpected_answer() {
    let server = serve(json!(true)).await;
    answer(
        &server,
        json!({ "sha": HEAD, "merge_method": "merge" }),
        200,
        json!({ "merged": true }),
    )
    .await;
    let setup = Setup::new(&server.uri());
    let args = ["merge", "octo/repo#7", "--method", "merge"];
    let error = setup.run(&args).await.unwrap_err();
    assert!(error.to_string().contains("unexpected answer"), "{error:#}");
}

#[tokio::test]
async fn fails_without_the_body_file() {
    let server = serve(json!(true)).await;
    let setup = Setup::new(&server.uri());
    let args = ["merge", "octo/repo#7", "--body-file", "missing.txt"];
    let error = setup.run(&args).await.unwrap_err();
    assert!(error.to_string().contains("missing.txt"), "{error:#}");
}

/// A dry run tells that the repository does not allow the method.
#[tokio::test]
async fn a_dry_run_checks_the_method() {
    let server = serve(json!(true)).await;
    allow(&server, true, false, false).await;
    let setup = Setup::new(&server.uri());
    let args = ["merge", "octo/repo#7", "--method", "merge", "--dry-run"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotMerged>());
    assert_eq!(
        text,
        format!("{READY}NOT_MERGED the repository does not allow merge merges\n")
    );
}

/// A rebase makes no merge commit for a subject or a body.
#[tokio::test]
async fn a_rebase_takes_no_message() {
    let server = serve(json!(true)).await;
    let setup = Setup::new(&server.uri());
    let args = [
        "merge",
        "octo/repo#7",
        "--method",
        "rebase",
        "--subject",
        "s",
    ];
    let error = setup.run(&args).await.unwrap_err();
    assert!(
        error.to_string().contains("no subject or body"),
        "{error:#}"
    );
}

#[tokio::test]
async fn merges_nothing_that_is_closed() {
    let server = serve_pull(json!(null), "closed").await;
    let setup = Setup::new(&server.uri());
    let args = ["merge", "octo/repo#7", "--method", "squash", "--dry-run"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotMerged>());
    assert!(
        text.ends_with("CLOSED\nNOT_READY\nNOT_MERGED not ready\n"),
        "{text}"
    );
}
