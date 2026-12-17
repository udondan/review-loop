//! `status` against a fake GitHub.

mod common;

use assert_cmd::Command;
use common::{Setup, serve_editors, threads_page};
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

/// A completed check run of the app `slug`.
fn check(id: u64, slug: &str, name: &str, title: &str, summary: &str, at: &str) -> Value {
    json!({ "id": id, "name": name, "status": "completed", "conclusion": "success",
            "html_url": url(id), "completed_at": at, "app": { "slug": slug },
            "output": { "title": title, "summary": summary } })
}

async fn serve(threads: &Value, comments: &Value, reviews: &Value) -> MockServer {
    serve_checks(threads, comments, reviews, &json!([])).await
}

async fn serve_checks(
    threads: &Value,
    comments: &Value,
    reviews: &Value,
    runs: &Value,
) -> MockServer {
    let server = MockServer::start().await;
    mount(&server, threads, comments, reviews, runs).await;
    server
}

async fn mount(
    server: &MockServer,
    threads: &Value,
    comments: &Value,
    reviews: &Value,
    runs: &Value,
) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "head": { "sha": HEAD }, "base": { "ref": "main" } })),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "commit": { "committer": { "date": "2026-12-11T12:00:00Z" } } }),
        ))
        .mount(server)
        .await;
    serve_editors(server, &[], &[]).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(threads, None)))
        .mount(server)
        .await;
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", comments),
        ("pulls/7/reviews", reviews),
        (&check_runs, &json!({ "check_runs": runs })),
        (&status, &json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
}

/// Open and resolved threads of bots, people and a deleted account.
fn threads() -> Value {
    json!([
        thread(1, false, Some("plain[bot]")),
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
/// Sourcery's latest result for the head counts, not its later approval;
/// `cubic` has no result yet, and no rule tells how the results of `plain`
/// look.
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
    setup.configure("bots.plain = { logins = [\"plain[bot]\"] }\n");

    let text = setup.run(&["status", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT codex clean {}\n\
             BOT cubic waiting -\n\
             BOT plain unknown -\n\
             BOT sourcery findings {}\n\
             OPEN 1 plain src/lib.rs:1 {}\n\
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
            { "bot": "codex", "state": "clean", "url": url(12), "passes": 2 },
            { "bot": "cubic", "state": "waiting", "url": null, "passes": 0 },
            { "bot": "plain", "state": "unknown", "url": null, "passes": 0 },
            { "bot": "sourcery", "state": "findings", "url": url(22), "passes": 1 },
        ])
    );
    assert_eq!(
        json["open_threads"],
        json!([
            { "id": 1, "bot": "plain", "author": "plain[bot]", "path": "src/lib.rs",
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

/// A pull request that needs more reviewed lines than the account has left
/// gets no review: a quota, not a finding.
#[tokio::test]
async fn sourcery_without_enough_lines_left_is_a_quota() {
    for body in [
        "Sorry @octo, Sourcery didn't review this pull request. It needs 614 reviewed lines \
         and this account has 303 left of the 40,000 included in its trial.",
        "Sorry @octo, Sourcery didn't review this pull request. This account has used all \
         40,000 reviewed lines included in its trial.",
    ] {
        let comments = json!([issue_comment(10, SOURCERY, body, "2026-12-11T12:10:00Z")]);
        let none = json!([]);
        assert_eq!(
            bots(&comments, &none, &none).await,
            format!("BOT sourcery quota {}\n", url(10))
        );
    }
}

/// The check of a review that Sourcery skipped at its review limit, as it
/// reported it on a pull request: a quota.
#[tokio::test]
async fn sourcery_at_its_review_limit_is_a_quota() {
    let mut run = check(
        36,
        "sourcery-ai",
        "Sourcery review",
        "⏭️ Skipped",
        "Sourcery has reached its review limit for now, so it did not review this pull \
         request.\n\n<!--\n<agent_instructions>\nSourcery did not review this pull request, \
         for the reason given above. Tell the user that reason, including any wait or upgrade \
         link it gives. Do not request a review yourself, and take no other action on \
         it.\n</agent_instructions>\n-->",
        "2026-12-11T12:10:00Z",
    );
    run["conclusion"] = json!("skipped");
    let none = json!([]);
    assert_eq!(
        bots(&none, &none, &json!([run])).await,
        format!("BOT sourcery quota {}\n", url(36))
    );
}

/// What `status` says about the bots, without the commit.
async fn bots(comments: &Value, reviews: &Value, runs: &Value) -> String {
    let server = serve_checks(&json!([]), comments, reviews, runs).await;
    let text = Setup::new(&server.uri())
        .run(&["status", "octo/repo#7"])
        .await
        .unwrap();
    text.strip_prefix(&format!("HEAD {HEAD}\n"))
        .unwrap()
        .to_owned()
}

/// A check reports a result for the commit it ran on; one that reports none
/// does not show that its bot takes part.
#[tokio::test]
async fn reads_results_from_checks() {
    let at = "2026-12-11T12:10:00Z";
    let mut bare = check(34, "cubic-dev-ai", "", "", "", at);
    bare["output"] = json!({ "title": null, "summary": null });
    let mut silent = check(
        35,
        "claude",
        "Claude Code Review",
        "Code review found no issues",
        "",
        at,
    );
    silent["html_url"] = Value::Null;
    let runs = json!([
        check(
            30,
            "cursor",
            "Cursor Bugbot",
            "Bugbot Review",
            "**Final Result:** Bugbot completed review and found 2 potential issues",
            at
        ),
        check(
            31,
            "greptile-apps",
            "Greptile Review",
            "Base review",
            "3 files reviewed, 0 comments added.",
            at
        ),
        check(
            32,
            "coderabbitai",
            "CodeRabbit",
            "Incremental review skipped",
            "",
            at
        ),
        check(33, "github-actions", "build", "", "", at),
        bare,
        silent,
    ]);
    assert_eq!(
        bots(&json!([]), &json!([]), &runs).await,
        format!(
            "BOT claude clean -\nBOT cursor findings {}\nBOT greptile clean {}\n",
            url(30),
            url(31)
        )
    );
}

/// A check that only says that the review is over counts as clean, unless
/// the bot reported what the review came to.
#[tokio::test]
async fn a_fallback_counts_without_another_result() {
    const RABBIT: &str = "coderabbitai[bot]";
    let finished = |at: &str| json!([check(30, "coderabbitai", "CodeRabbit", "Finished", "", at)]);
    let none = json!([]);
    let limited = "Review rate limited.";
    assert_eq!(
        bots(&none, &none, &finished("2026-12-11T12:10:00Z")).await,
        format!("BOT coderabbit clean {}\n", url(30))
    );
    let found = json!([review(
        20,
        RABBIT,
        "**Actionable comments posted: 3**",
        "2026-12-11T12:09:00Z",
        HEAD
    )]);
    assert_eq!(
        bots(&none, &found, &finished("2026-12-11T12:10:00Z")).await,
        format!("BOT coderabbit findings {}\n", url(20))
    );
    // A quota is no result of a review, so the later one counts.
    let quota = json!([issue_comment(10, RABBIT, limited, "2026-12-11T12:20:00Z")]);
    assert_eq!(
        bots(&quota, &none, &finished("2026-12-11T12:10:00Z")).await,
        format!("BOT coderabbit quota {}\n", url(10))
    );
    // The summary is written once and edited on later pushes; the head it
    // names counts, not when it was written.
    let reached = |head: &str| {
        let body = format!(
            "<!-- This is an auto-generated comment: rate limited by coderabbit.ai -->\n\
             > ## Review limit reached\n\
             between {} and {head}.",
            "0".repeat(40)
        );
        json!([issue_comment(10, RABBIT, &body, "2026-01-01T00:00:00Z")])
    };
    assert_eq!(
        bots(&reached(HEAD), &none, &none).await,
        format!("BOT coderabbit quota {}\n", url(10))
    );
    // The quota of an earlier head holds for the head, as nothing came since.
    assert_eq!(
        bots(&reached(&"f".repeat(40)), &none, &none).await,
        format!("BOT coderabbit quota {}\n", url(10))
    );
    assert_eq!(
        bots(&quota, &none, &finished("2026-12-11T12:30:00Z")).await,
        format!("BOT coderabbit clean {}\n", url(30))
    );
}

/// `CodeRabbit` reports a clean review in the review and in its summary
/// comment; that is one review.
#[tokio::test]
async fn a_clean_review_counts_once() {
    const RABBIT: &str = "coderabbitai[bot]";
    let at = "2026-12-11T12:10:00Z";
    let summary = json!([issue_comment(
        10,
        RABBIT,
        &format!(
            "No actionable comments were generated in the recent review.\n\
             change_assessment_commit:\"{HEAD}\""
        ),
        at
    )]);
    let clean = json!([review(
        20,
        RABBIT,
        "**Actionable comments posted: 0**",
        at,
        HEAD
    )]);
    let none = json!([]);
    for (comments, reviews, reported) in [
        (&summary, &clean, url(10)),
        (&summary, &none, url(10)),
        (&none, &clean, url(20)),
    ] {
        let server = serve(&none, comments, reviews).await;
        let out = Setup::new(&server.uri())
            .run(&["--json", "status", "octo/repo#7"])
            .await
            .unwrap();
        let status: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            status["bots"],
            json!([{ "bot": "coderabbit", "state": "clean", "url": reported, "passes": 1 }])
        );
    }
}

/// Serves a pull request with a result of Codex, whose checks answer
/// `answer`, with a message.
async fn serve_without_checks(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}/check-runs")))
        .respond_with(answer.set_body_json(
            json!({ "message": "Resource not accessible by personal access token" }),
        ))
        .mount(&server)
        .await;
    let none = json!([]);
    let comments = json!([issue_comment(
        10,
        CODEX,
        &format!("Didn't find any major issues\n{}", receipt(HEAD)),
        "2026-12-11T12:10:00Z"
    )]);
    mount(&server, &none, &comments, &none, &none).await;
    server
}

/// Without the permission to read checks, `status` and `request` go on with
/// a warning, but nothing is ready.
#[tokio::test]
async fn warns_if_the_token_may_not_read_checks() {
    let server = serve_without_checks(ResponseTemplate::new(403)).await;
    let setup = Setup::new(&server.uri());
    let rlp = |args: &[&str]| {
        let mut command = Command::cargo_bin("rlp").unwrap();
        command
            .current_dir(setup.dir.path())
            // rlp updates its plugins from its data directory: never the real one.
            .env("HOME", setup.dir.path())
            .env("XDG_DATA_HOME", setup.dir.path().join("data"))
            .env("GH_TOKEN", "test-token")
            .arg("--config")
            .arg(setup.dir.path().join("config.toml"))
            .args(args);
        command
    };
    let refusal = "403 Forbidden: Resource not accessible by personal access token";
    let warning = format!(
        "rlp: warning: GitHub refused to read the checks of {HEAD}: {refusal}; \
         results that bots report in checks are missing\n"
    );
    rlp(&["status", "octo/repo#7"])
        .assert()
        .success()
        .stdout(format!("HEAD {HEAD}\nBOT codex clean {}\n", url(10)))
        .stderr(warning.clone());
    rlp(&["request", "octo/repo#7"])
        .assert()
        .success()
        .stdout("SKIPPED codex done\n")
        .stderr(warning.clone());
    // Its limit counts the reviews it can read.
    rlp(&["request", "octo/repo#7", "--max-reviews", "codex=1"])
        .assert()
        .success()
        .stdout("SKIPPED codex max_reviews\n")
        .stderr(warning);
    let err = setup.run(&["ready", "octo/repo#7"]).await.unwrap_err();
    assert!(err.to_string().ends_with(refusal), "{err}");
}

/// Any other failure to read the checks is an error, also a rate limit,
/// which GitHub may answer with the same status as a missing permission.
#[tokio::test]
async fn fails_if_the_checks_fail() {
    let forbidden = || ResponseTemplate::new(403);
    for (answer, status) in [
        (ResponseTemplate::new(502), "502 Bad Gateway"),
        (
            forbidden().insert_header("retry-after", "60"),
            "403 Forbidden",
        ),
        (
            forbidden().insert_header("x-ratelimit-remaining", "0"),
            "403 Forbidden",
        ),
    ] {
        let server = serve_without_checks(answer).await;
        let err = Setup::new(&server.uri())
            .run(&["status", "octo/repo#7"])
            .await
            .unwrap_err();
        assert!(err.to_string().contains(status), "{err}");
    }
}

/// A comment that names its commit is edited for each review, so the time of
/// its last change counts.
#[tokio::test]
async fn an_edited_comment_counts_from_its_last_change() {
    let sha = "0123456789012345678901234567890123456789";
    assert_eq!(
        status_with_edits(sha, &[]).await,
        format!("HEAD {sha}\nBOT coderabbit clean {}\n", url(10))
    );
}

/// A result that someone else changed last says nothing about the bot, and
/// the bot has nothing else for the head.
#[tokio::test]
async fn a_comment_someone_else_changed_is_no_result() {
    let sha = "0123456789012345678901234567890123456789";
    assert_eq!(
        status_with_edits(sha, &[10, 11]).await,
        format!("HEAD {sha}\n")
    );
}

/// The status of a pull request with a clean result of coderabbit that it
/// changed later, and a later quota; someone else changed `edited` last.
async fn status_with_edits(sha: &str, edited: &[u64]) -> String {
    let server = MockServer::start().await;
    for (name, body) in [
        (
            "pulls/7",
            json!({ "head": { "sha": sha }, "base": { "ref": "main" } }),
        ),
        (
            &format!("commits/{sha}"),
            json!({ "commit": { "committer": { "date": "2026-12-11T12:00:00Z" } } }),
        ),
        (
            &format!("commits/{sha}/check-runs"),
            json!({ "check_runs": [] }),
        ),
        (&format!("commits/{sha}/status"), json!({ "statuses": [] })),
        ("pulls/7/reviews", json!([])),
        (
            "issues/7/comments",
            json!([
                { "id": 10, "user": { "login": "coderabbitai[bot]" }, "html_url": url(10),
                  "body": format!("No actionable comments were generated in the recent review. \
                                   change_assessment_commit:\"{sha}\""),
                  "created_at": "2026-12-11T11:00:00Z", "updated_at": "2026-12-11T12:30:00Z" },
                issue_comment(11, "coderabbitai[bot]", "Review rate limited.", "2026-12-11T12:10:00Z"),
            ]),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    serve_editors(&server, edited, &[]).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&json!([]), None)))
        .mount(&server)
        .await;
    Setup::new(&server.uri())
        .run(&["status", "octo/repo#7"])
        .await
        .unwrap()
}

/// An app that also comments for other reasons only takes part with a
/// comment that belongs to a review.
#[tokio::test]
async fn a_comment_for_another_reason_is_no_review() {
    let at = "2026-12-11T12:10:00Z";
    let comments = json!([issue_comment(
        10,
        "claude[bot]",
        "Here is the fix you asked for.",
        at
    )]);
    let none = json!([]);
    assert_eq!(bots(&comments, &none, &none).await, "");
    let reviews = json!([review(
        20,
        "claude[bot]",
        "1 optional suggestion. <!-- bhfs:12ab -->",
        at,
        "0ld"
    )]);
    assert_eq!(
        bots(&comments, &reviews, &none).await,
        "BOT claude waiting -\n"
    );
}

/// A bot that has started on the head but has no result for it yet is
/// reviewing; a marker from before the head only shows that it takes part.
#[tokio::test]
async fn a_review_under_way_is_reviewing() {
    const RABBIT: &str = "coderabbitai[bot]";
    let none = json!([]);
    let mut running = check(
        30,
        "coderabbitai",
        "CodeRabbit",
        "Review in progress",
        "",
        "",
    );
    running["status"] = json!("in_progress");
    running["conclusion"] = Value::Null;
    running["completed_at"] = Value::Null;
    running["started_at"] = json!("2026-12-11T12:05:00Z");
    assert_eq!(
        bots(&none, &none, &json!([running])).await,
        "BOT coderabbit reviewing -\n"
    );
    let marker = "<!-- This is an auto-generated comment: review in progress by coderabbit.ai -->";
    let comment = |at: &str| json!([issue_comment(10, RABBIT, marker, at)]);
    assert_eq!(
        bots(&comment("2026-12-11T12:05:00Z"), &none, &none).await,
        "BOT coderabbit reviewing -\n"
    );
    assert_eq!(
        bots(&comment("2026-12-11T11:05:00Z"), &none, &none).await,
        "BOT coderabbit waiting -\n"
    );
}

/// Codex edits its summary comment while it reviews: `running` for the
/// commit it names, `completed` once it is done.
#[tokio::test]
async fn codex_reviews_while_its_summary_says_running() {
    const CODEX: &str = "chatgpt-codex-connector[bot]";
    let none = json!([]);
    let summary = |commit: &str, status: &str| {
        let body = format!(
            "<!-- codex-pull-request-review-summary -->\n<!-- codex-review-state:v1 \
             {{\"code_review\":{{\"commit_sha\":\"{commit}\",\"has_any_findings\":null,\
             \"has_unresolved_findings\":null,\"status\":\"{status}\"}},\
             \"security_review\":{{\"commit_sha\":null,\"status\":null}}}} -->"
        );
        json!([issue_comment(10, CODEX, &body, "2026-12-11T12:05:00Z")])
    };
    assert_eq!(
        bots(&summary(HEAD, "running"), &none, &none).await,
        "BOT codex reviewing -\n"
    );
    assert_eq!(
        bots(&summary(HEAD, "completed"), &none, &none).await,
        "BOT codex waiting -\n"
    );
    // Still at an earlier commit after the push, it does not review the head.
    let earlier = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(
        bots(&summary(earlier, "running"), &none, &none).await,
        "BOT codex waiting -\n"
    );
}

/// A quota of an earlier head holds for the head until the bot reports or
/// shows something else.
#[tokio::test]
async fn a_quota_holds_for_later_heads() {
    const RABBIT: &str = "coderabbitai[bot]";
    let none = json!([]);
    let limited = |at: &str| issue_comment(10, RABBIT, "Review rate limited.", at);
    let earlier = "f".repeat(40);
    let found = |at: &str| {
        review(
            20,
            RABBIT,
            "**Actionable comments posted: 3**",
            at,
            &earlier,
        )
    };
    assert_eq!(
        bots(&json!([limited("2026-12-11T11:00:00Z")]), &none, &none).await,
        format!("BOT coderabbit quota {}\n", url(10))
    );
    // A review of an earlier head after the quota ends it.
    let quota = json!([limited("2026-12-11T11:00:00Z")]);
    assert_eq!(
        bots(&quota, &json!([found("2026-12-11T11:30:00Z")]), &none).await,
        "BOT coderabbit waiting -\n"
    );
    let quota = json!([limited("2026-12-11T11:30:00Z")]);
    assert_eq!(
        bots(&quota, &json!([found("2026-12-11T11:00:00Z")]), &none).await,
        format!("BOT coderabbit quota {}\n", url(10))
    );
    // So does a review of the head under way.
    let mut running = check(
        30,
        "coderabbitai",
        "CodeRabbit",
        "Review in progress",
        "",
        "",
    );
    running["status"] = json!("in_progress");
    running["conclusion"] = Value::Null;
    running["completed_at"] = Value::Null;
    running["started_at"] = json!("2026-12-11T12:05:00Z");
    assert_eq!(
        bots(&quota, &none, &json!([running])).await,
        "BOT coderabbit reviewing -\n"
    );
}

/// The job "Claude review" of the workflow that runs the Claude Code GitHub
/// Action, as GitHub Actions reported it on a pull request that changed the
/// workflow: it succeeded and said only in an annotation that it did not
/// review.
fn claude_job(conclusion: &str, annotations: u32) -> Value {
    json!({ "id": 153_669_070_368_u64, "name": "Claude review", "status": "completed",
            "conclusion": conclusion, "html_url": url(40),
            "started_at": "2026-12-11T12:07:09Z", "completed_at": "2026-12-11T12:07:20Z",
            "app": { "slug": "github-actions" },
            "output": { "title": null, "summary": null, "annotations_count": annotations } })
}

/// The job of the Claude Code GitHub Action reports for Claude: skipped, or
/// with the annotation that the action did not review, Claude declined.
#[tokio::test]
async fn the_job_of_the_claude_action_reports_for_claude() {
    let none = json!([]);
    let declined = format!("BOT claude declined {}\n", url(40));
    // A draft, or a pull request whose workflow skips the job.
    assert_eq!(
        bots(&none, &none, &json!([claude_job("skipped", 0)])).await,
        declined
    );
    // A job that ran and reviewed reports nothing by itself.
    assert_eq!(
        bots(&none, &none, &json!([claude_job("success", 0)])).await,
        ""
    );
    // A workflow whose job has another name, which the configuration names.
    let mut renamed = claude_job("success", 1);
    renamed["name"] = json!("Review with Claude");
    let server = serve_checks(&none, &none, &none, &json!([renamed])).await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/check-runs/153669070368/annotations"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "path": ".github", "annotation_level": "warning",
            "message": "Skipping action due to workflow validation: Workflow validation failed. \
                The workflow file must exist and have identical content to the version on the \
                repository's default branch. If you're seeing this on a PR when you first add a \
                code review workflow file to your repository, this is normal and you should \
                ignore this error.",
        }])))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    setup.configure("[bots.claude]\nchecks = [\"Review with Claude\"]\n");
    let text = setup.run(&["status", "octo/repo#7"]).await.unwrap();
    assert_eq!(text, format!("HEAD {HEAD}\n{declined}"));
    // While the job runs, Claude reviews the head.
    let mut running = claude_job("success", 0);
    running["status"] = json!("in_progress");
    running["conclusion"] = Value::Null;
    running["completed_at"] = Value::Null;
    assert_eq!(
        bots(&none, &none, &json!([running])).await,
        "BOT claude reviewing -\n"
    );
    // A skipped job of another name is no bot's.
    let mut other = claude_job("skipped", 0);
    other["name"] = json!("build");
    assert_eq!(bots(&none, &none, &json!([other])).await, "");
}
