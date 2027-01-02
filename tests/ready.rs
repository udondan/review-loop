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
    merged: bool,
    title: &'static str,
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
            merged: false,
            title: "fix: a\tbug\u{1b}",
        }
    }
}

async fn serve(pull: Pull) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "labels": pull.labels,
                    "mergeable": pull.mergeable, "state": pull.state, "title": pull.title,
                    "merged": pull.merged, "merge_commit_sha": "f00d" }),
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
        // rlp updates its plugins from its data directory: never the real one.
        .env("HOME", setup.dir.path())
        .env("XDG_DATA_HOME", setup.dir.path().join("data"))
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

/// The JSON tells a merged pull request from one closed without a merge.
#[tokio::test]
async fn tells_merged_from_closed() {
    for merged in [true, false] {
        let server = serve(Pull {
            state: json!("closed"),
            merged,
            ..Pull::default()
        })
        .await;
        let setup = Setup::new(&server.uri());
        let (result, text) = setup.run_out(&["--json", "ready", "octo/repo#7"]).await;
        assert!(result.unwrap_err().is::<NotReady>());
        let json: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["closed"], true);
        assert_eq!(json["merged"], merged);
    }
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
            // On one line, without control characters.
            "title": "fix: a bug?",
            "head": HEAD,
            "bots": [
                { "bot": "plain", "ready": false, "state": "unknown", "passes": 0,
                  "needed": 1, "url": null, "waived": false },
                { "bot": "sourcery", "ready": false, "state": "findings", "passes": 1,
                  "needed": 2, "url": url(22), "waived": false },
            ],
            "open_threads": [],
            "checks": [],
            "passed": [
                { "name": "build", "state": "success", "url": "https://github.com/octo/repo/runs/1" },
            ],
            "conflict": false,
            "behind": false,
            "closed": false,
            "merged": false,
            // Saved or forgotten parts of it move this file on.
            "stamp": setup.store().stamp(&"octo/repo#7".parse().unwrap()),
        })
    );
    let stamp = setup.store().stamp(&"octo/repo#7".parse().unwrap());
    assert!(stamp.exists(), "{}", stamp.display());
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
        (["--max-reviews", "nobody=2"], "unknown bot nobody"),
        (["--waive", "nobody"], "unknown bot nobody"),
        (["--clean-streak", "codex"], "expected bot=n, got \"codex\""),
        (["--clean-streak", "codex=x"], "not a count: \"x\""),
        (
            ["--max-reviews", "codex=0"],
            "max_reviews must be at least 1",
        ),
        (["--max-reviews", "codex"], "expected bot=n, got \"codex\""),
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
        labels: json!([{ "name": "rlp:sourcery:off" }]),
        ..declined()
    })
    .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/events"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "event": "labeled", "actor": { "login": "owner" },
            "label": { "name": "rlp:sourcery:off" } }])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/collaborators/owner/permission"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "permission": "write" })))
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert!(text.ends_with("READY\n"), "{text}");
    // Without an off label, labels waive nothing.
    setup.configure("ready.off_label = \"\"\n");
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

/// Serves the pull request with its head in the repository itself, not in
/// a fork.
async fn serve_own_branch(server: &MockServer) {
    let repo = json!({ "full_name": "octo/repo" });
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "head": { "sha": HEAD, "repo": repo }, "base": { "ref": "main", "repo": repo },
            "title": "fix: a bug", "merged": false
        })))
        .with_priority(1)
        .mount(server)
        .await;
}

/// A pull request behind its base is still not ready where the repository
/// brings it up to date by itself, but says so: by the configuration of its
/// base branch, or by the loaded one. Not for a fork, which it can't update.
#[tokio::test]
async fn says_when_the_repository_updates_a_branch_behind_its_base() {
    let server = serve(Pull::default()).await;
    serve_base(&server, strict_rules(), forbidden()).await;
    serve_distance(&server, 2).await;
    serve_own_branch(&server).await;
    let repo_file = |text: &str| {
        Mock::given(method("GET"))
            .and(path("/repos/octo/repo/contents/.github/review-loop.toml"))
            .and(query_param("ref", "main"))
            .respond_with(ResponseTemplate::new(200).set_body_string(text))
    };
    let mounted = repo_file("[ready]\nupdates_branches = true\n")
        .mount_as_scoped(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.ends_with("BEHIND updating\nNOT_READY\n"), "{text}");
    let (_, json) = setup.run_out(&["ready", "octo/repo#7", "--json"]).await;
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        (json["behind"].clone(), json["updating"].clone()),
        (json!(true), json!(true))
    );
    drop(mounted);

    let mounted = repo_file("[ready]\nupdates_branches = \"yes\"\n")
        .mount_as_scoped(&server)
        .await;
    let error = setup.run(&["ready", "octo/repo#7"]).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("ready.updates_branches must be true or false"),
        "{error:#}"
    );
    drop(mounted);

    let setup = Setup::new(&server.uri());
    setup.configure("\n[ready]\nupdates_branches = true\n");
    let (_, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(text.ends_with("BEHIND updating\nNOT_READY\n"), "{text}");

    // The same pull request from a fork.
    let fork = serve(Pull::default()).await;
    serve_base(&fork, strict_rules(), forbidden()).await;
    serve_distance(&fork, 2).await;
    let setup = Setup::new(&fork.uri());
    setup.configure("\n[ready]\nupdates_branches = true\n");
    let (_, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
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

/// A check the base requires that the head does not have yet is pending,
/// whether a rule or the protection wants it; one that passed is not listed.
/// The protection counts too where the rules are strict already.
#[tokio::test]
async fn not_ready_without_a_required_check() {
    let server = serve(Pull::default()).await;
    let rules = ResponseTemplate::new(200).set_body_json(json!([
        { "type": "required_status_checks",
          "parameters": {
              "strict_required_status_checks_policy": true,
              "required_status_checks": [{ "context": "build" }, { "context": "test" }],
          } },
    ]));
    let protection = ResponseTemplate::new(200)
        .set_body_json(json!({ "strict": false, "contexts": ["lint", "test"] }));
    serve_base(&server, rules, protection).await;
    serve_distance(&server, 0).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let end = "CHECK pending lint -\nCHECK pending test -\nNOT_READY\n";
    assert!(text.ends_with(end), "{text}");
}

/// Serves a base that requires `test`, and the workflow runs of the head:
/// the run 1 of the workflow 10 reported `test`, and the run 2 of the
/// workflow 20 reported `build`, both passed; `later` are the runs since.
async fn serve_runs(later: &[Value]) -> MockServer {
    let check = |name: &str, suite: u64| {
        json!({ "name": name, "status": "completed", "conclusion": "success",
                "html_url": format!("https://github.com/octo/repo/runs/{name}"),
                "check_suite": { "id": suite } })
    };
    let server = serve(Pull {
        runs: json!([check("test", 100), check("build", 200)]),
        ..Pull::default()
    })
    .await;
    let rules = ResponseTemplate::new(200).set_body_json(json!([
        { "type": "required_status_checks",
          "parameters": { "required_status_checks": [{ "context": "test" }] } },
    ]));
    serve_base(&server, rules, forbidden()).await;
    let mut runs = later.to_vec();
    runs.extend([
        workflow_run(2, 20, 200, "success"),
        workflow_run(1, 10, 100, "success"),
    ]);
    let waiting: Vec<&Value> = runs
        .iter()
        .filter(|run| run["conclusion"] == "action_required")
        .collect();
    for (key, value, runs) in [
        ("status", "action_required", json!(waiting)),
        ("page", "1", json!(runs)),
    ] {
        Mock::given(method("GET"))
            .and(path("/repos/octo/repo/actions/runs"))
            .and(query_param("head_sha", HEAD))
            .and(query_param(key, value))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "workflow_runs": runs })),
            )
            .mount(&server)
            .await;
    }
    server
}

fn workflow_run(id: u64, workflow: u64, suite: u64, conclusion: &str) -> Value {
    json!({ "id": id, "workflow_id": workflow, "check_suite_id": suite,
            "conclusion": conclusion,
            "html_url": format!("https://github.com/octo/repo/actions/runs/{id}") })
}

/// The newest run of a required check waits for approval, as on a pull
/// request from a fork: GitHub no longer counts the earlier pass.
#[tokio::test]
async fn not_ready_while_a_required_check_waits_for_approval() {
    let waits = workflow_run(3, 10, 300, "action_required");
    let server = serve_runs(&[waits]).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let run = "https://github.com/octo/repo/actions/runs/3";
    let warning = format!("WARNING check \"test\" waits for approval of its workflow run: {run}\n");
    assert!(text.contains(&warning), "{text}");
    let end = format!("CHECK pending test {run}\nNOT_READY\n");
    assert!(text.ends_with(&end), "{text}");

    // Nothing is merged either, and a watch goes on.
    let (_, text) = setup.run_out(&["merge", "octo/repo#7"]).await;
    assert!(text.contains(&end), "{text}");
    let args = ["watch", "octo/repo#7", "--timeout", "0"];
    let (_, text) = setup.run_out(&args).await;
    assert!(text.contains(&warning), "{text}");
    assert!(text.ends_with("TIMEOUT\n"), "{text}");
}

/// A run that waits counts only if it is the newest of its workflow and a
/// required check comes from it.
#[tokio::test]
async fn ready_while_other_runs_wait_for_approval() {
    let waits = |id, workflow| workflow_run(id, workflow, id * 100, "action_required");
    for later in [
        vec![],
        // The workflow of `build`, and one that reported nothing yet.
        vec![waits(4, 30), waits(3, 20)],
        // A later run of the workflow of `test` needed no approval.
        vec![workflow_run(4, 10, 400, "success"), waits(3, 10)],
    ] {
        let server = serve_runs(&later).await;
        let setup = Setup::new(&server.uri());
        let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
        assert!(text.ends_with("\nREADY\n"), "{text}");
        assert!(!text.contains("approval"), "{text}");
    }
}

/// Where the token may not read the workflow runs, none waits.
#[tokio::test]
async fn ready_where_the_workflow_runs_can_not_be_read() {
    let server = serve_runs(&[workflow_run(3, 10, 300, "action_required")]).await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/actions/runs"))
        .respond_with(forbidden())
        .with_priority(1)
        .mount(&server)
        .await;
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

/// `--max-age` takes each part of the pull request that a command read that
/// recently from the store, without asking GitHub, and works out the
/// readiness from them anew; older parts are read again.
#[tokio::test]
async fn takes_young_parts_from_the_store() {
    let server = serve(Pull {
        threads: json!([thread(31, false)]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, live) = setup.run_out(&["--json", "ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    server.reset().await;
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "600"];
    let (result, kept) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(kept, live);
    // With other bots active, it is worked out from the same parts.
    setup.configure("ready.bots = [\"codex\"]\n");
    let (result, other) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let other: Value = serde_json::from_str(&other).unwrap();
    let bots = other["bots"].as_array().unwrap();
    assert!(bots.iter().all(|bot| bot["bot"] == "codex"), "{other}");
    let status = ["status", "octo/repo#7", "--max-age", "600"];
    assert!(setup.run(&status).await.unwrap().contains("31"));
    // Too old: GitHub is asked.
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "0"];
    let (result, _) = setup.run_out(&args).await;
    assert!(!result.unwrap_err().is::<NotReady>());
    // merge always asks GitHub, so it has no such option.
    let args = ["merge", "octo/repo#7", "--max-age", "600"];
    let (result, _) = setup.run_out(&args).await;
    let err = result.unwrap_err().to_string();
    assert!(err.contains("--max-age"), "{err}");
}

/// Codex reviewed two earlier commits and not the head.
fn earlier_reviews() -> Value {
    let codex = |id: u64, commit: &str| {
        json!({ "id": id, "user": { "login": "chatgpt-codex-connector[bot]" },
                "body": format!("Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `{commit}`"),
                "html_url": url(id), "created_at": "2026-12-11T11:00:00Z" })
    };
    json!([codex(40, "aaa1111"), codex(41, "bbb2222")])
}

/// Serves the checks of the commits of the pull request and the heads force
/// pushes replaced: none.
async fn serve_commit_checks(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("HEAD_REF_FORCE_PUSHED_EVENT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "timelineItems": {
                "pageInfo": { "hasNextPage": false, "endCursor": null },
                "nodes": [],
            } } }
        } })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("checkSuites"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "commits": { "nodes": [] } } }
        } })))
        .mount(server)
        .await;
}

/// A bot with as many reviews of the pull request as its `max_reviews` is
/// not waited for, unless one of its threads is open or it reviews the head.
#[tokio::test]
async fn a_bot_at_its_limit_is_not_waited_for() {
    let server = serve(Pull {
        comments: earlier_reviews(),
        ..Pull::default()
    })
    .await;
    serve_commit_checks(&server).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&[
            "ready",
            "octo/repo#7",
            "--bot",
            "codex",
            "--max-reviews",
            "codex=3",
        ])
        .await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!("HEAD {HEAD}\nBOT codex waiting waiting 0/1 - max_reviews 2/3\nNOT_READY\n")
    );
    setup.configure("bots.codex.ready.max_reviews = 2\n");
    let text = setup
        .run(&["ready", "octo/repo#7", "--bot", "codex"])
        .await
        .unwrap();
    assert_eq!(
        text,
        format!("HEAD {HEAD}\nBOT codex ready waiting 0/1 - max_reviews 2/2\nREADY\n")
    );
    let json = setup
        .run(&["--json", "ready", "octo/repo#7", "--bot", "codex"])
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["bots"][0]["reviews"], 2);
    assert_eq!(json["bots"][0]["max_reviews"], 2);
}

/// An open thread of a bot at its limit still blocks.
#[tokio::test]
async fn a_bot_at_its_limit_waits_for_its_threads() {
    let open = json!({ "id": "T50", "isResolved": false, "path": "src/lib.rs",
        "line": 5, "originalLine": 5, "comments": { "nodes": [{
            "databaseId": 50, "author": { "login": "chatgpt-codex-connector[bot]" },
            "body": "finding", "url": url(50), "createdAt": "2026-12-11T11:00:00Z",
            "originalCommit": { "oid": "bbb2222" },
        }] } });
    let server = serve(Pull {
        comments: earlier_reviews(),
        threads: json!([open]),
        ..Pull::default()
    })
    .await;
    serve_commit_checks(&server).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&[
            "ready",
            "octo/repo#7",
            "--bot",
            "codex",
            "--max-reviews",
            "codex=1",
        ])
        .await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(
        text.starts_with(&format!(
            "HEAD {HEAD}\nBOT codex waiting waiting 0/1 - max_reviews 2/1\n"
        )),
        "{text}"
    );
}

/// The result of Claude for the head, with an issue only in its summary.
fn claude_result(id: u64) -> Value {
    json!({ "id": id, "user": { "login": "claude[bot]" },
            "body": format!("The loop never ends.\n\nReview result: 1 issue found in {HEAD}"),
            "html_url": url(id), "created_at": "2026-12-11T12:40:00Z" })
}

fn says(id: u64, login: &str, body: &str, at: &str) -> Value {
    json!({ "id": id, "user": { "login": login }, "body": body,
            "html_url": url(id), "created_at": at })
}

fn claude_thread(resolved: bool, commit: &Value) -> Value {
    let mut thread = thread(40, resolved);
    let comment = &mut thread["comments"]["nodes"][0];
    comment["author"]["login"] = json!("claude");
    comment["originalCommit"] = commit.clone();
    thread
}

async fn claude_is_ready(threads: Value, answers: &[Value]) -> (bool, String) {
    let mut comments = vec![claude_result(14)];
    comments.extend_from_slice(answers);
    let server = serve(Pull {
        threads,
        comments: json!(comments),
        reviews: json!([]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&["ready", "octo/repo#7", "--bot", "claude"])
        .await;
    (result.is_ok(), text)
}

/// A result that names an issue without an inline comment on the commit is
/// open until someone answers it.
#[tokio::test]
async fn a_result_without_its_findings_needs_an_answer() {
    let open = format!(
        "HEAD {HEAD}\n\
         BOT claude waiting findings 1/1 {}\n\
         OPEN 14 claude - {}\n\
         NOT_READY\n",
        url(14),
        url(14)
    );
    let later = "2026-12-11T12:50:00Z";
    for (threads, answers) in [
        (json!([]), vec![]),
        // Threads of another commit and of another bot.
        (
            json!([
                claude_thread(true, &json!({ "oid": "0ld" })),
                thread(30, true)
            ]),
            vec![],
        ),
        // An earlier comment, one of a bot, and links to other comments.
        (
            json!([]),
            vec![
                says(15, "me", &url(14), "2026-12-11T12:30:00Z"),
                says(16, "codex", "No link.", later),
                says(17, "chatgpt-codex-connector[bot]", &url(14), later),
                says(18, "me", &url(141), later),
            ],
        ),
    ] {
        assert_eq!(
            claude_is_ready(threads, &answers).await,
            (false, open.clone())
        );
    }

    let answer = format!("{}\n\nFixed in abc.", url(14));
    for (threads, answers) in [
        (
            json!([claude_thread(true, &json!({ "oid": HEAD }))]),
            vec![],
        ),
        // GitHub no longer tells the commit.
        (json!([claude_thread(true, &Value::Null)]), vec![]),
        (json!([]), vec![says(15, "me", &answer, later)]),
    ] {
        let (ready, text) = claude_is_ready(threads, &answers).await;
        assert!(ready, "{text}");
    }
}

/// A push does not settle it: the result of an earlier head stays open.
#[tokio::test]
async fn a_result_without_its_findings_stays_open_after_a_push() {
    let mut earlier = claude_result(13);
    earlier["body"] = json!("The loop never ends.\n\nReview result: 1 issue found in 01dc0de");
    earlier["created_at"] = json!("2026-12-11T10:00:00Z");
    let (ready, text) = claude_is_ready(
        json!([claude_thread(true, &json!({ "oid": HEAD }))]),
        &[earlier],
    )
    .await;
    assert!(!ready, "{text}");
    assert!(
        text.contains(&format!("OPEN 13 claude - {}", url(13))),
        "{text}"
    );
    assert!(!text.contains("OPEN 14"), "{text}");
}

/// An answer given on GitHub or from another machine, which the store does
/// not know, settles it for `report` too.
#[tokio::test]
async fn an_answer_on_github_settles_a_result_without_its_findings() {
    let server = serve(Pull {
        threads: json!([]),
        comments: json!([
            claude_result(14),
            says(15, "me", &url(14), "2026-12-11T12:50:00Z")
        ]),
        reviews: json!([]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let report = setup.run(&["report", "octo/repo#7"]).await.unwrap();
    assert!(!report.contains("OPEN"), "{report}");
}

/// Such a result is listed, and answered, like any finding.
#[tokio::test]
async fn a_result_without_its_findings_is_a_finding() {
    let server = serve(Pull {
        threads: json!([]),
        comments: json!([claude_result(14)]),
        reviews: json!([]),
        ..Pull::default()
    })
    .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_string_contains(url(14)))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let report = setup.run(&["report", "octo/repo#7"]).await.unwrap();
    assert!(report.contains("OPEN 14 claude"), "{report}");
    setup
        .run(&["reject", "octo/repo#7", "14", "--reason", "It ends."])
        .await
        .unwrap();
    let report = setup.run(&["report", "octo/repo#7"]).await.unwrap();
    assert!(!report.contains("OPEN"), "{report}");
}

/// The job that runs Claude's review of the head.
fn claude_job(id: u64, conclusion: &str, completed: &str) -> Value {
    json!({ "id": id, "name": "Claude review", "status": "completed", "conclusion": conclusion,
            "html_url": url(id), "started_at": "2026-12-11T12:20:00Z", "completed_at": completed,
            "app": { "slug": "github-actions" },
            "output": { "title": null, "summary": null, "annotations_count": 0 } })
}

/// The lines about Claude, with the jobs `runs` and `comments`.
async fn claude_lines(runs: Value, comments: Value, more: &[&str]) -> Vec<String> {
    let server = serve(Pull {
        comments,
        reviews: json!([]),
        runs,
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = [&["ready", "octo/repo#7", "--bot", "claude"], more].concat();
    let (_, text) = setup.run_out(&args).await;
    text.lines()
        .filter(|line| line.starts_with("WARNING") || line.starts_with("BOT"))
        .map(str::to_owned)
        .collect()
}

const JOB_DONE: &str = "2026-12-11T12:30:00Z";

fn no_result() -> String {
    format!("WARNING claude: check \"Claude review\" is done, but there is no result for {HEAD}")
}

/// A review job that passed without a result brings none any more, and the
/// bot is not done.
#[tokio::test]
async fn warns_of_a_check_without_a_result() {
    let waiting = "BOT claude waiting waiting 0/1 -";
    let job = claude_job(40, "success", JOB_DONE);
    let lines = claude_lines(json!([job]), json!([]), &[]).await;
    assert_eq!(lines, [no_result(), waiting.into()]);

    // A result for an earlier commit is none for the head.
    let earlier = says(
        14,
        "claude[bot]",
        "Review result: no issues found in 1234567",
        "2026-12-11T12:10:00Z",
    );
    let lines = claude_lines(json!([job]), json!([earlier]), &[]).await;
    assert_eq!(lines, [no_result(), waiting.into()]);

    // The comment of a review that never got further.
    let working = says(
        14,
        "claude[bot]",
        "Claude is working…",
        "2026-12-11T12:21:00Z",
    );
    let lines = claude_lines(json!([job]), json!([working]), &[]).await;
    assert_eq!(lines[0], no_result());

    // A job that failed first and passed when it ran again.
    let failed = claude_job(39, "failure", "2026-12-11T12:25:00Z");
    let lines = claude_lines(json!([failed, job]), json!([]), &[]).await;
    assert_eq!(lines[0], no_result());
}

/// Nothing to warn of while the result can still come, or without one to
/// wait for.
#[tokio::test]
async fn does_not_warn_while_a_result_may_come() {
    let job = claude_job(40, "success", JOB_DONE);
    let now = jiff::Timestamp::now().to_string();
    let mut running = claude_job(41, "success", JOB_DONE);
    running["status"] = json!("in_progress");
    running["conclusion"] = Value::Null;
    running["completed_at"] = Value::Null;
    let mut build = job.clone();
    build["name"] = json!("build");
    let later = says(
        14,
        "claude[bot]",
        "Claude is working…",
        "2026-12-11T12:31:00Z",
    );
    for (case, runs, comments, more) in [
        // The result may be posted right after the job.
        (
            "just done",
            json!([claude_job(40, "success", &now)]),
            json!([]),
            &[][..],
        ),
        ("runs again", json!([job, running]), json!([]), &[]),
        (
            "failed",
            json!([claude_job(40, "failure", JOB_DONE)]),
            json!([]),
            &[],
        ),
        (
            "skipped",
            json!([claude_job(40, "skipped", JOB_DONE)]),
            json!([]),
            &[],
        ),
        ("no job of the bot", json!([build]), json!([]), &[]),
        ("a review since", json!([job]), json!([later]), &[]),
        ("a result", json!([job]), json!([claude_result(14)]), &[]),
        ("waived", json!([job]), json!([]), &["--waive", "claude"]),
    ] {
        let lines = claude_lines(runs, comments, more).await;
        assert_eq!(lines.len(), 1, "{case}: {lines:?}");
        assert!(lines[0].starts_with("BOT claude "), "{case}: {lines:?}");
    }
}

/// A closed pull request waits for nothing.
#[tokio::test]
async fn does_not_warn_once_closed() {
    let server = serve(Pull {
        state: json!("closed"),
        runs: json!([claude_job(40, "success", JOB_DONE)]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let (_, text) = setup
        .run_out(&["ready", "octo/repo#7", "--bot", "claude"])
        .await;
    assert!(!text.contains("WARNING"), "{text}");
}
