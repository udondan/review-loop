//! `status` against a fake GitHub.

mod common;

use common::{Setup, threads_page};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "abc123def";
const CODEX: &str = "chatgpt-codex-connector[bot]";
const SOURCERY: &str = "sourcery-ai[bot]";

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#c{id}")
}

fn thread(id: u64, resolved: bool, login: Option<&str>) -> Value {
    let comments = match login {
        Some(login) => json!([{
            "databaseId": id, "author": { "login": login }, "body": "finding", "url": url(id),
            "createdAt": "2026-12-11T12:00:00Z", "originalCommit": { "oid": HEAD },
        }]),
        None => json!([{
            "databaseId": id, "author": null, "body": "finding", "url": url(id),
            "createdAt": "2026-12-11T12:00:00Z", "originalCommit": { "oid": HEAD },
        }]),
    };
    json!({ "id": format!("T{id}"), "isResolved": resolved, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": comments } })
}

fn issue_comment(id: u64, login: &str, body: &str, at: &str) -> Value {
    json!({ "id": id, "user": { "login": login }, "body": body, "html_url": url(id),
            "created_at": at })
}

fn review(id: u64, login: &str, body: &str, at: &str, commit: &str) -> Value {
    json!({ "id": id, "user": { "login": login }, "body": body, "html_url": url(id),
            "submitted_at": at, "commit_id": commit, "state": "COMMENTED" })
}

fn receipt(commit: &str) -> String {
    format!("<!-- codex-review-receipt -->\n**Reviewed commit:** `{commit}`")
}

async fn serve(threads: &Value, comments: &Value, reviews: &Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "head": { "sha": HEAD } })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "commit": { "committer": { "date": "2026-12-11T12:00:00Z" } } }),
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(threads, None)))
        .mount(&server)
        .await;
    for (name, body) in [
        ("issues/7/comments", comments),
        ("pulls/7/reviews", reviews),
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

/// Open and resolved threads of bots, people and a deleted account.
fn threads() -> Value {
    json!([
        thread(1, false, Some("coderabbitai[bot]")),
        thread(2, false, Some("user-1")),
        thread(3, true, Some(CODEX)),
        thread(4, false, None),
        { "id": "T5", "isResolved": false, "path": null, "line": null, "originalLine": null,
          "comments": { "nodes": [] } },
        // A bot that only replies in a thread of someone else.
        { "id": "T6", "isResolved": true, "path": "src/lib.rs", "line": 6, "originalLine": 6,
          "comments": { "nodes": [
              thread(6, true, Some("user-1"))["comments"]["nodes"][0],
              thread(7, true, Some("cubic-dev-ai[bot]"))["comments"]["nodes"][0],
          ] } },
    ])
}

/// Codex found nothing in the head, after findings in an older commit;
/// Sourcery's latest result for the head counts, not its later approval; the
/// `coderabbit` adapter knows no results.
#[tokio::test]
async fn shows_the_result_of_each_bot_and_the_open_threads() {
    let threads = threads();
    let comments = json!([
        issue_comment(
            10,
            CODEX,
            "You have reached your Codex usage limits for code reviews.",
            "2026-12-11T11:00:00Z"
        ),
        issue_comment(11, "user-1", "@codex review", "2026-12-11T12:01:00Z"),
        // Replaced by the newer result 12.
        issue_comment(
            14,
            CODEX,
            "Codex usage limits have been reached for code reviews.",
            "2026-12-11T12:10:00Z"
        ),
        issue_comment(
            12,
            CODEX,
            "Codex Review: Didn't find any major issues.\n\n\
                      **Reviewed commit:** `abc123d`",
            "2026-12-11T12:30:00Z"
        ),
        issue_comment(
            13,
            CODEX,
            "To use Codex here, set up a Codex environment.",
            "2026-12-11T12:31:00Z"
        ),
    ]);
    let reviews = json!([
        // Results are matched by the commit they name, not by their time.
        review(20, CODEX, &receipt("0ld"), "2026-12-11T12:45:00Z", "0ld"),
        review(21, CODEX, &receipt("abc123d"), "2026-12-11T12:20:00Z", HEAD),
        review(
            22,
            SOURCERY,
            "Hey - I've found 2 issues, and left some high level feedback:",
            "2026-12-11T11:55:00Z",
            HEAD
        ),
        review(23, SOURCERY, "Approved.", "2026-12-11T12:40:00Z", HEAD),
        review(
            24,
            SOURCERY,
            "I've reviewed your changes and they look great!",
            "2026-12-11T12:50:00Z",
            "0ld"
        ),
    ]);
    let server = serve(&threads, &comments, &reviews).await;
    let setup = Setup::new(&server.uri());

    let text = setup.run(&["status", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT coderabbit unknown -\n\
             BOT codex clean {}\n\
             BOT cubic unknown -\n\
             BOT sourcery findings {}\n\
             OPEN 1 coderabbit src/lib.rs:1 {}\n\
             OPEN 2 user-1 src/lib.rs:2 {}\n\
             OPEN 4 - src/lib.rs:4 {}\n",
            url(12),
            url(22),
            url(1),
            url(2),
            url(4)
        )
    );

    let json: Value = serde_json::from_str(
        &setup
            .run(&["--json", "status", "octo/repo#7"])
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(json["head"], HEAD);
    assert_eq!(
        json["bots"],
        json!([
            { "bot": "coderabbit", "state": "unknown", "url": null, "passes": 0 },
            { "bot": "codex", "state": "clean", "url": url(12), "passes": 2 },
            { "bot": "cubic", "state": "unknown", "url": null, "passes": 0 },
            { "bot": "sourcery", "state": "findings", "url": url(22), "passes": 1 },
        ])
    );
    assert_eq!(
        json["open_threads"],
        json!([
            { "id": 1, "bot": "coderabbit", "author": "coderabbitai[bot]", "path": "src/lib.rs",
              "line": 1, "url": url(1) },
            { "id": 2, "bot": null, "author": "user-1", "path": "src/lib.rs", "line": 2,
              "url": url(2) },
            { "id": 4, "bot": null, "author": null, "path": "src/lib.rs", "line": 4,
              "url": url(4) },
        ])
    );
}

/// A bot whose results are all for older commits waits for the head; a
/// result without a commit counts for the head if it came after it.
#[tokio::test]
async fn waits_for_a_result_for_the_head() {
    let comments = json!([issue_comment(
        10,
        CODEX,
        "Codex usage limits have been reached for code reviews.",
        "2026-12-11T12:10:00Z"
    ),]);
    let reviews = json!([review(
        22,
        SOURCERY,
        "Hey - I've found 1 issue",
        "2026-12-11T11:00:00Z",
        "0ld"
    ),]);
    let server = serve(&json!([]), &comments, &reviews).await;
    let text = Setup::new(&server.uri())
        .run(&["status", "octo/repo#7"])
        .await
        .unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\nBOT codex quota {}\nBOT sourcery waiting -\n",
            url(10)
        )
    );
}
