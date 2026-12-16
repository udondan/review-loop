//! `ready` against a fake GitHub.

mod common;

use assert_cmd::Command;
use common::{Setup, serve_editors, threads_page};
use review_loop::cli::NotReady;
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "abc123def";

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#c{id}")
}

fn thread(id: u64, resolved: bool) -> Value {
    json!({ "id": format!("T{id}"), "isResolved": resolved, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": [{
                "databaseId": id, "author": { "login": "sourcery-ai[bot]" }, "body": "finding",
                "url": url(id), "createdAt": "2026-12-11T12:00:00Z",
                "originalCommit": { "oid": HEAD },
            }] } })
}

/// Codex found nothing in the head, Sourcery found something; `plain` took
/// part, but its adapter does not say how its results look.
fn comments() -> Value {
    json!([
        { "id": 12, "user": { "login": "chatgpt-codex-connector[bot]" },
          "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
          "html_url": url(12), "created_at": "2026-12-11T12:30:00Z" },
        { "id": 13, "user": { "login": "plain[bot]" }, "body": "summary",
          "html_url": url(13), "created_at": "2026-12-11T12:31:00Z" },
    ])
}

fn reviews() -> Value {
    json!([{ "id": 22, "user": { "login": "sourcery-ai[bot]" },
             "body": "Hey - I've found 1 issue", "html_url": url(22),
             "submitted_at": "2026-12-11T12:20:00Z", "commit_id": HEAD, "state": "COMMENTED" }])
}

fn passed() -> Value {
    json!([{ "name": "build", "status": "completed", "conclusion": "success",
             "html_url": "https://github.com/octo/repo/runs/1" }])
}

/// The pull request with its threads, conversation and checks.
struct Pull {
    threads: Value,
    comments: Value,
    reviews: Value,
    runs: Value,
    statuses: Value,
    labels: Value,
    /// Whether GitHub can merge it; null while it has not computed that.
    mergeable: Value,
    /// `open` or `closed`; null counts as open.
    state: Value,
}

impl Default for Pull {
    fn default() -> Self {
        Self {
            threads: json!([thread(30, true)]),
            comments: comments(),
            reviews: reviews(),
            runs: passed(),
            statuses: json!([]),
            labels: json!([]),
            mergeable: json!(null),
            state: json!(null),
        }
    }
}

async fn serve(pull: Pull) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "labels": pull.labels,
                    "mergeable": pull.mergeable, "state": pull.state }),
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
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&pull.threads, None)))
        .mount(&server)
        .await;
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", pull.comments),
        ("pulls/7/reviews", pull.reviews),
        (&check_runs, json!({ "check_runs": pull.runs })),
        (&status, json!({ "statuses": pull.statuses })),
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

/// Runs the `rlp` binary with the configuration of `setup`.
fn rlp(setup: &Setup, args: &[&str]) -> Command {
    let mut command = Command::cargo_bin("rlp").unwrap();
    command
        .current_dir(setup.dir.path())
        .env("GH_TOKEN", "test-token")
        .arg("--config")
        .arg(setup.dir.path().join("config.toml"))
        .args(args);
    command
}

/// Every bot whose results rlp can read is done and nothing else is open.
#[tokio::test]
async fn ready_when_every_bot_is_done() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("bots.plain = { logins = [\"plain[bot]\"] }\n");
    // A bot needs at least one result, even with a streak of 0.
    let args = ["ready", "octo/repo#7", "--clean-streak", "sourcery=0"];
    let text = setup.run(&args).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT codex ready clean 1/1 {}\n\
             BOT sourcery ready findings 1/1 {}\n\
             READY\n",
            url(12),
            url(22)
        )
    );
    rlp(&setup, &["ready", "octo/repo#7"]).assert().code(0);
}

/// Waits for a second pass, a bot that did not take part, an open thread
/// and the checks that did not pass.
#[tokio::test]
async fn not_ready_while_something_is_open() {
    let server = serve(Pull {
        threads: json!([thread(30, true), thread(31, false)]),
        runs: json!([
            passed()[0],
            { "name": "lint", "status": "completed", "conclusion": "failure",
              "html_url": "https://github.com/octo/repo/runs/2" },
        ]),
        statuses: json!([{ "context": "deploy", "state": "pending", "target_url": null }]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = [
        "ready",
        "octo/repo#7",
        "--bot",
        "sourcery,gemini,codex,sourcery",
        "--clean-streak",
        "codex=2",
    ];
    let (result, text) = setup.run_out(&args).await;
    let err = result.unwrap_err();
    assert!(err.is::<NotReady>());
    assert_eq!(err.to_string(), "the pull request is not ready");
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT codex waiting clean 1/2 {}\n\
             BOT gemini waiting waiting 0/1 -\n\
             BOT sourcery waiting findings 1/1 {}\n\
             OPEN 31 sourcery src/lib.rs:31 {}\n\
             CHECK failure lint https://github.com/octo/repo/runs/2\n\
             CHECK pending deploy -\n\
             NOT_READY\n",
            url(12),
            url(22),
            url(31)
        )
    );
    rlp(&setup, &args)
        .assert()
        .code(1)
        .stdout(predicates::str::ends_with("NOT_READY\n"));
}

/// A conflict with the base blocks a pull request that is ready otherwise.
#[tokio::test]
async fn not_ready_with_a_conflict() {
    let server = serve(Pull {
        mergeable: json!(false),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.ends_with("CONFLICT\nNOT_READY\n"), "{text}");
}

/// A closed or merged pull request is never ready, though every bot is done
/// and every check passed.
#[tokio::test]
async fn not_ready_when_closed() {
    let server = serve(Pull {
        state: json!("closed"),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.ends_with("CLOSED\nNOT_READY\n"), "{text}");
}

/// The configuration decides which bots are required and how many passes
/// they need.
#[tokio::test]
async fn follows_the_configuration() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure(
        "bots.plain = { logins = [\"plain[bot]\"], ready = { required = true } }\n\
         bots.codex.ready = { required = false }\n\
         bots.sourcery.ready = { clean_streak = 2 }\n",
    );
    let (result, text) = setup.run_out(&["--json", "ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let json: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        json,
        json!({
            "ready": false,
            "head": HEAD,
            "bots": [
                { "bot": "plain", "ready": false, "state": "unknown", "passes": 0,
                  "needed": 1, "url": null, "waived": false },
                { "bot": "sourcery", "ready": false, "state": "findings", "passes": 1,
                  "needed": 2, "url": url(22), "waived": false },
            ],
            "open_threads": [],
            "checks": [],
            "conflict": false,
            "behind": false,
            "closed": false,
        })
    );
}

/// A check that did not pass blocks a pull request that is ready otherwise.
#[tokio::test]
async fn not_ready_while_a_check_runs() {
    let server = serve(Pull {
        statuses: json!([{ "context": "deploy", "state": "pending", "target_url": null }]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(
        text.ends_with(
            "BOT sourcery ready findings 1/1 https://github.com/octo/repo/pull/7#c22\n\
                        CHECK pending deploy -\nNOT_READY\n"
        ),
        "{text}"
    );
}

/// A later error or quota for the head ends the streak of a bot.
#[tokio::test]
async fn a_later_error_ends_the_streak() {
    let mut comments = comments();
    comments.as_array_mut().unwrap().push(json!({
        "id": 14, "user": { "login": "chatgpt-codex-connector[bot]" },
        "body": "Codex usage limits have been reached for code reviews.",
        "html_url": url(14), "created_at": "2026-12-11T12:40:00Z",
    }));
    let server = serve(Pull {
        comments,
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&["ready", "octo/repo#7", "--bot", "codex"])
        .await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\nBOT codex waiting quota 1/1 {}\nNOT_READY\n",
            url(14)
        )
    );
}

/// Before any bot took part, nothing has reviewed the pull request.
#[tokio::test]
async fn not_ready_without_a_bot() {
    let server = serve(Pull {
        threads: json!([]),
        comments: json!([]),
        reviews: json!([]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(text, format!("HEAD {HEAD}\nNOT_READY\n"));
}

#[tokio::test]
async fn rejects_unknown_bots_and_bad_streaks() {
    let setup = Setup::new("http://127.0.0.1:9");
    setup.configure("bots.gemini.enabled = false\n");
    for (args, error) in [
        (["--bot", "nobody"], "unknown bot nobody"),
        (["--bot", "gemini"], "unknown bot gemini"),
        (["--clean-streak", "nobody=2"], "unknown bot nobody"),
        (["--waive", "nobody"], "unknown bot nobody"),
        (["--clean-streak", "codex"], "expected bot=n, got \"codex\""),
        (["--clean-streak", "codex=x"], "not a count: \"x\""),
    ] {
        let mut all = vec!["ready", "octo/repo#7"];
        all.extend(args);
        let (result, text) = setup.run_out(&all).await;
        let err = result.unwrap_err();
        assert!(err.to_string().contains(error), "{err}");
        assert_eq!(text, "");
    }
}

/// Sourcery would not review the head because the pull request is too
/// large.
fn declined() -> Pull {
    Pull {
        reviews: json!([{ "id": 23, "user": { "login": "sourcery-ai[bot]" },
                          "body": "Sorry, this pull request is too large to review.",
                          "html_url": url(23), "submitted_at": "2026-12-11T12:20:00Z",
                          "commit_id": HEAD, "state": "COMMENTED" }]),
        ..Pull::default()
    }
}

/// A bot that declined the head blocks the pull request: waiting would not
/// change that.
#[tokio::test]
async fn a_declined_review_blocks() {
    let server = serve(declined()).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT codex ready clean 1/1 {}\n\
             BOT sourcery waiting declined 0/1 {}\n\
             NOT_READY\n",
            url(12),
            url(23)
        )
    );
}

/// `--waive` and the waiver label let the pull request go without the bot.
#[tokio::test]
async fn a_waived_bot_does_not_block() {
    let server = serve(declined()).await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["ready", "octo/repo#7", "--waive", "sourcery"])
        .await
        .unwrap();
    assert!(
        text.ends_with(&format!(
            "BOT sourcery waived declined 0/1 {}\nREADY\n",
            url(23)
        )),
        "{text}"
    );

    let server = serve(Pull {
        labels: json!([{ "name": "rlp-waive:sourcery" }]),
        ..declined()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert!(text.ends_with("READY\n"), "{text}");
    // Without a waiver label, labels waive nothing.
    setup.configure("ready.waive_label = \"\"\n");
    let (result, _) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
}

/// A bot configured to be skipped when it declines is not required.
#[tokio::test]
async fn a_declined_bot_can_be_skipped() {
    let server = serve(declined()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("bots.sourcery.ready = { on_declined = \"skip\" }\n");
    let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\nBOT codex ready clean 1/1 {}\nREADY\n",
            url(12)
        )
    );
}

/// `ready.bots` chooses the bots to wait for, instead of those that took
/// part; a bot there must be known.
#[tokio::test]
async fn waits_for_the_active_bots() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("ready.bots = [\"codex\"]\n");
    let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\nBOT codex ready clean 1/1 {}\nREADY\n",
            url(12)
        )
    );
    setup.configure("bots.codex.enabled = false\n");
    let err = setup.run(&["ready", "octo/repo#7"]).await.unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "ready.bots of the user configuration: unknown bot codex"
    );
}

/// Serves the rules and the protection of the base branch, `main`, and how
/// far the head is behind it.
async fn serve_base(server: &MockServer, rules: ResponseTemplate, protection: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/rules/branches/main"))
        .respond_with(rules)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/repos/octo/repo/branches/main/protection/required_status_checks",
        ))
        .respond_with(protection)
        .mount(server)
        .await;
}

fn strict_rules() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!([
        { "type": "deletion" },
        { "type": "required_status_checks",
          "parameters": { "strict_required_status_checks_policy": true } },
    ]))
}

fn forbidden() -> ResponseTemplate {
    ResponseTemplate::new(403).set_body_json(json!({ "message": "Must have admin rights" }))
}

async fn serve_distance(server: &MockServer, behind_by: u64) {
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/compare/main...{HEAD}")))
        .and(query_param("per_page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "behind_by": behind_by })))
        .mount(server)
        .await;
}

/// A base that wants branches up to date blocks a pull request behind it.
#[tokio::test]
async fn not_ready_when_behind_its_base() {
    let server = serve(Pull::default()).await;
    serve_base(&server, strict_rules(), forbidden()).await;
    serve_distance(&server, 2).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.ends_with("BEHIND\nNOT_READY\n"), "{text}");
}

/// The protection of the base can want it too; a head up to date is ready.
#[tokio::test]
async fn ready_when_up_to_date_with_its_base() {
    let server = serve(Pull::default()).await;
    let rules = ResponseTemplate::new(200).set_body_json(json!([{ "type": "deletion" }]));
    let protection = ResponseTemplate::new(200).set_body_json(json!({ "strict": true }));
    serve_base(&server, rules, protection).await;
    serve_distance(&server, 0).await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert!(text.ends_with("\nREADY\n"), "{text}");
}

/// Where the token may not read the rules, nothing is behind; where
/// GitHub fails, so does `ready`.
#[tokio::test]
async fn behind_only_where_the_rules_can_be_read() {
    let server = serve(Pull::default()).await;
    serve_base(&server, forbidden(), forbidden()).await;
    serve_distance(&server, 2).await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert!(text.ends_with("\nREADY\n"), "{text}");

    let server = serve(Pull::default()).await;
    serve_base(&server, ResponseTemplate::new(500), forbidden()).await;
    let setup = Setup::new(&server.uri());
    let err = setup.run(&["ready", "octo/repo#7"]).await.unwrap_err();
    assert!(err.to_string().contains("rules of main"), "{err}");
}

/// `--max-age` shows the readiness read last while it is that young,
/// without asking GitHub; older or none, it reads it anew.
#[tokio::test]
async fn shows_the_readiness_read_last() {
    let server = serve(Pull {
        threads: json!([thread(31, false)]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "600"];
    let (result, live) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    server.reset().await;
    let (result, saved) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(saved, live);
    let ready: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(ready["open_threads"][0]["id"], 31, "{ready}");
    // Found with other options, it is not this call's: GitHub is asked.
    let other = [
        "--json",
        "ready",
        "octo/repo#7",
        "--max-age",
        "600",
        "--waive",
        "codex",
    ];
    let (result, _) = setup.run_out(&other).await;
    assert!(!result.unwrap_err().is::<NotReady>());
    // So is one found before the active bots changed.
    setup.configure("ready.bots = [\"codex\"]\n");
    let (result, _) = setup.run_out(&args).await;
    assert!(!result.unwrap_err().is::<NotReady>());
    // A misspelt bot fails before anything kept is shown.
    let typo = [
        "--json",
        "ready",
        "octo/repo#7",
        "--max-age",
        "600",
        "--bot",
        "nobot",
    ];
    let (result, _) = setup.run_out(&typo).await;
    let err = result.unwrap_err().to_string();
    assert!(err.contains("unknown bot nobot"), "{err}");
    // Too old: GitHub is asked, and it is gone.
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "0"];
    let (result, _) = setup.run_out(&args).await;
    assert!(!result.unwrap_err().is::<NotReady>());
    // merge always asks GitHub, so it has no such option.
    let args = ["merge", "octo/repo#7", "--max-age", "600"];
    let (result, _) = setup.run_out(&args).await;
    let err = result.unwrap_err().to_string();
    assert!(err.contains("--max-age"), "{err}");
}

/// A readiness that can't be kept still shows.
#[tokio::test]
async fn shows_the_readiness_it_cannot_keep() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    std::fs::create_dir_all(setup.dir.path().join("store")).unwrap();
    std::fs::write(setup.dir.path().join("store/github"), "").unwrap();
    let args = ["ready", "octo/repo#7", "--clean-streak", "sourcery=0"];
    rlp(&setup, &args)
        .assert()
        .code(0)
        .stderr(predicates::str::contains("rlp: warning: can't write"));
}
