//! `watch` against a fake GitHub.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Setup, serve_behind, serve_editors, threads_page};
use review_loop::cli::NotReady;
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, VERSION};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const HEAD: &str = "abc123def";

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#c{id}")
}

fn thread(id: u64, login: &str, body: &str, resolved: bool) -> Value {
    json!({ "id": format!("T{id}"), "isResolved": resolved, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": [{
                "databaseId": id, "author": { "login": login }, "body": body,
                "url": url(id), "createdAt": "2026-12-11T12:00:00Z",
                "originalCommit": { "oid": HEAD },
            }] } })
}

fn codex_clean() -> Value {
    json!({ "id": 12, "user": { "login": "chatgpt-codex-connector[bot]" },
            "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
            "html_url": url(12), "created_at": "2026-12-11T12:30:00Z" })
}

fn sourcery_review() -> Value {
    json!({ "id": 22, "user": { "login": "sourcery-ai[bot]" },
            "body": "Hey - I've found 1 issue", "html_url": url(22),
            "submitted_at": "2026-12-11T12:20:00Z", "commit_id": HEAD, "state": "COMMENTED" })
}

fn run(name: &str, state: &str, conclusion: Option<&str>) -> Value {
    json!({ "name": name, "status": state, "conclusion": conclusion,
            "html_url": format!("https://github.com/octo/repo/runs/{name}") })
}

/// The pull request: Codex found nothing in the head, Sourcery found
/// something, and every check passed.
struct Pull {
    state: &'static str,
    threads: Value,
    comments: Value,
    reviews: Value,
    runs: Value,
    /// Whether GitHub can merge it; null while it has not computed that.
    mergeable: Value,
}

impl Default for Pull {
    fn default() -> Self {
        Self {
            state: "open",
            threads: json!([thread(30, "sourcery-ai[bot]", "finding", true)]),
            comments: json!([codex_clean()]),
            reviews: json!([sourcery_review()]),
            runs: json!([run("build", "completed", Some("success"))]),
            mergeable: json!(null),
        }
    }
}

/// Serves `pull`. Mocks mounted before take precedence.
async fn serve(server: &MockServer, pull: Pull) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "state": pull.state,
                    "mergeable": pull.mergeable }),
        ))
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
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&pull.threads, None)))
        .mount(server)
        .await;
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", pull.comments),
        ("pulls/7/reviews", pull.reviews),
        (&check_runs, json!({ "check_runs": pull.runs })),
        (&status, json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
}

fn rejected(id: &str, finding: &str) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind: Kind::Rejected,
        bot: Some("sourcery".into()),
        author: "sourcery-ai[bot]".into(),
        url: format!("u{id}"),
        path: Some("src/old.rs".into()),
        line: Some(1),
        commit: Some("old".into()),
        finding: finding.into(),
        reason: Some("Not a bug.".into()),
        fixed_sha: None,
        same_as: None,
        rule: None,
        at: "2026-12-11T10:00:00Z".parse().unwrap(),
    }
}

const BOTS_DONE: &str = "BOT codex ready clean 1/1 https://github.com/octo/repo/pull/7#c12\n\
                         BOT sourcery ready findings 1/1 https://github.com/octo/repo/pull/7#c22\n";

/// Ready at the first poll; bots that are done are not asked again.
#[tokio::test]
async fn stops_when_ready() {
    let server = MockServer::start().await;
    serve(&server, Pull::default()).await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["watch", "octo/repo#7", "--request"])
        .await
        .unwrap();
    assert_eq!(text, format!("HEAD {HEAD}\n{BOTS_DONE}READY\n"));
}

/// Reports a failed poll and the checks as they change, until it is ready.
#[tokio::test]
async fn reports_changes_until_ready() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(502))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}/check-runs")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "check_runs": [
            // Two checks of the same name.
            run("build", "in_progress", None),
            json!({ "name": "build", "status": "completed", "conclusion": "failure",
                    "html_url": "https://github.com/octo/repo/runs/lint" }),
        ] })),
        )
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    serve(&server, Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("watch.interval_secs = 0\n");
    let (result, text) = setup.run_out(&["watch", "octo/repo#7"]).await;
    result.unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].starts_with("ERROR GitHub refused to read octo/repo#7"),
        "{text}"
    );
    assert_eq!(
        lines[1..].join("\n") + "\n",
        format!(
            "HEAD {HEAD}\n{BOTS_DONE}\
             CHECK pending build https://github.com/octo/repo/runs/build\n\
             CHECK failure build https://github.com/octo/repo/runs/lint\n\
             CHECK success build https://github.com/octo/repo/runs/build\n\
             CHECK success build https://github.com/octo/repo/runs/lint\n\
             READY\n"
        )
    );
}

/// A check run again is reported with its new run: its failed run is not
/// said to pass while the new one runs, and its pass links the new run.
#[tokio::test]
async fn reports_a_rerun_with_its_new_run() {
    for running in [true, false] {
        let server = MockServer::start().await;
        let failed = json!({ "name": "build", "status": "completed", "conclusion": "failure",
                             "html_url": "https://github.com/octo/repo/runs/1" });
        let mut answers = vec![json!([failed])];
        if running {
            answers.push(json!([run("build", "in_progress", None)]));
        }
        for (priority, runs) in (1_u8..).zip(answers) {
            Mock::given(method("GET"))
                .and(path(format!("/repos/octo/repo/commits/{HEAD}/check-runs")))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({ "check_runs": runs })),
                )
                .up_to_n_times(1)
                .with_priority(priority)
                .mount(&server)
                .await;
        }
        serve(&server, Pull::default()).await;
        let setup = Setup::new(&server.uri());
        setup.configure("watch.interval_secs = 0\n");
        let text = setup.run(&["watch", "octo/repo#7"]).await.unwrap();
        let pending = if running {
            "CHECK pending build https://github.com/octo/repo/runs/build\n"
        } else {
            ""
        };
        assert_eq!(
            text,
            format!(
                "HEAD {HEAD}\n{BOTS_DONE}\
                 CHECK failure build https://github.com/octo/repo/runs/1\n\
                 {pending}\
                 CHECK success build https://github.com/octo/repo/runs/build\n\
                 READY\n"
            )
        );
    }
}

/// A job that needs the one run again has no run until that one is done: it
/// is not said to pass meanwhile, and the pull request is not ready. If no
/// new run comes, the watch does not wait for ever.
#[tokio::test]
async fn waits_for_the_new_run_of_a_check() {
    let failed = json!({ "name": "required", "status": "completed", "conclusion": "failure",
                         "html_url": "https://github.com/octo/repo/runs/1" });
    for (comes, polls) in [(true, 4), (false, 7)] {
        let server = MockServer::start().await;
        let build = run("build", "completed", Some("success"));
        let mut answers = vec![
            (1, json!([build, failed])),
            (1, json!([run("build", "in_progress", None)])),
        ];
        answers.push(if comes {
            (1, json!([build]))
        } else {
            (u64::MAX, json!([build]))
        });
        if comes {
            let required = run("required", "completed", Some("success"));
            answers.push((u64::MAX, json!([build, required])));
        }
        for (priority, (times, runs)) in (1_u8..).zip(answers) {
            Mock::given(method("GET"))
                .and(path(format!("/repos/octo/repo/commits/{HEAD}/check-runs")))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({ "check_runs": runs })),
                )
                .up_to_n_times(times)
                .with_priority(priority)
                .mount(&server)
                .await;
        }
        serve(&server, Pull::default()).await;
        let setup = Setup::new(&server.uri());
        setup.configure("watch.interval_secs = 0\n");
        let text = setup.run(&["watch", "octo/repo#7"]).await.unwrap();
        let passed = if comes {
            "CHECK success required https://github.com/octo/repo/runs/required\n"
        } else {
            ""
        };
        assert_eq!(
            text,
            format!(
                "HEAD {HEAD}\n{BOTS_DONE}\
                 CHECK failure required https://github.com/octo/repo/runs/1\n\
                 CHECK pending build https://github.com/octo/repo/runs/build\n\
                 CHECK success build https://github.com/octo/repo/runs/build\n\
                 {passed}\
                 READY\n"
            )
        );
        let requests = server.received_requests().await.unwrap();
        let polled = requests
            .iter()
            .filter(|r| r.url.path().ends_with("/check-runs"))
            .count();
        assert_eq!(polled, polls);
    }
}

/// A conflict is reported once, however often the watch polls.
#[tokio::test]
async fn reports_a_conflict_once() {
    let server = MockServer::start().await;
    let pull = Pull {
        mergeable: json!(false),
        ..Pull::default()
    };
    serve(&server, pull).await;
    let setup = Setup::new(&server.uri());
    let args = ["watch", "octo/repo#7", "--interval", "0", "--timeout", "1"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!("HEAD {HEAD}\n{BOTS_DONE}CONFLICT\nTIMEOUT\n"),
        "{text}"
    );
    // It polled more than once, and still reported the conflict once.
    let requests = server.received_requests().await.unwrap();
    let polls = requests
        .iter()
        .filter(|r| r.url.path() == "/repos/octo/repo/pulls/7")
        .count();
    assert!(polls > 1, "{polls}");
}

#[tokio::test]
async fn stops_when_closed() {
    let server = MockServer::start().await;
    let pull = Pull {
        state: "closed",
        ..Pull::default()
    };
    serve(&server, pull).await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["watch", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(text, "CLOSED\n");
}

/// A thread a person opened keeps the pull request from getting ready; the
/// thread of a bot is a finding.
#[tokio::test]
async fn stops_when_the_time_is_up() {
    let server = MockServer::start().await;
    let pull = Pull {
        threads: json!([
            thread(31, "user-1", "Why?", false),
            thread(32, "sourcery-ai[bot]", "A new finding.", false),
        ]),
        ..Pull::default()
    };
    serve(&server, pull).await;
    let setup = Setup::new(&server.uri());
    let args = ["watch", "octo/repo#7", "--timeout", "0", "--json"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let events: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let names: Vec<&str> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["head", "finding", "bot", "bot", "thread", "timeout"],
        "{text}"
    );
    assert_eq!(events[1]["id"], "32");
    assert_eq!(events[2]["bot"], "codex");
    assert_eq!(events[2]["ready"], true);
    // Its open thread keeps Sourcery from being ready.
    assert_eq!(events[3]["ready"], false);
    assert_eq!(events[4]["id"], 31);
    assert_eq!(events[4]["author"], "user-1");
    let text = setup.run_out(&args[..4]).await.1;
    assert!(
        text.contains(&format!("THREAD 31 user-1 src/lib.rs:31 {}\n", url(31))),
        "{text}"
    );
}

#[tokio::test]
async fn gives_up_after_failed_polls() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(502))
        .expect(5)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&["watch", "octo/repo#7", "--interval", "0"])
        .await;
    let err = format!("{:#}", result.unwrap_err());
    assert!(
        err.starts_with("5 polls in a row failed: GitHub refused to read octo/repo#7"),
        "{err}"
    );
    assert_eq!(text.lines().count(), 5, "{text}");
    assert!(text.lines().all(|l| l.starts_with("ERROR ")), "{text}");
}

/// Answers the next `times` looks at the pull request with a rate limit.
async fn serve_limited(server: &MockServer, times: u64, wait: &str) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("retry-after", wait)
                .set_body_json(json!({ "message": "API rate limit exceeded" })),
        )
        .up_to_n_times(times)
        .with_priority(1)
        .mount(server)
        .await;
}

/// More polls in a row than may fail, each after a reset already past.
#[tokio::test]
async fn goes_on_after_a_rate_limit() {
    let server = MockServer::start().await;
    serve(&server, Pull::default()).await;
    serve_limited(&server, 6, "-5").await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&["watch", "octo/repo#7", "--interval", "0"])
        .await;
    result.unwrap();
    let limited: Vec<&str> = text.lines().filter(|l| l.starts_with("LIMITED ")).collect();
    assert_eq!(limited.len(), 1, "{text}");
    assert!(limited[0].contains("; the limit resets at 20"), "{text}");
    assert!(!text.contains("ERROR"), "{text}");
    assert!(text.ends_with("READY\n"), "{text}");
}

#[tokio::test]
async fn waits_for_the_reset() {
    let server = MockServer::start().await;
    serve(&server, Pull::default()).await;
    serve_limited(&server, 1, "1").await;
    let setup = Setup::new(&server.uri());
    let start = std::time::Instant::now();
    let args = ["watch", "octo/repo#7", "--interval", "0", "--json"];
    let (result, text) = setup.run_out(&args).await;
    result.unwrap();
    // The reset is told in whole seconds, and a second more passes.
    let waited = start.elapsed();
    assert!(waited >= std::time::Duration::from_secs(1), "{waited:?}");
    let first: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(first["event"], "limited");
    assert!(first["until"].is_string(), "{text}");
}

#[tokio::test]
async fn stops_in_time_at_a_rate_limit() {
    let server = MockServer::start().await;
    serve_limited(&server, 1, "3600").await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup
        .run_out(&["watch", "octo/repo#7", "--timeout", "1"])
        .await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.starts_with("LIMITED ") && text.ends_with("TIMEOUT\n"));
}

#[tokio::test]
async fn refuses_unknown_bots() {
    let server = MockServer::start().await;
    let setup = Setup::new(&server.uri());
    let err = setup
        .run(&["watch", "octo/repo#7", "--clean-streak", "nope=2"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "unknown bot nope");
}

/// Codex has no result yet: it is asked once for the head. A finding that
/// repeats a rejected one is answered like it.
async fn serve_waiting(server: &MockServer, setup: &Setup, more: &[Value]) {
    let pr: PrRef = "octo/repo#7".parse().unwrap();
    setup
        .store()
        .append(&pr, &rejected("100", "Same old."))
        .unwrap();
    let mut threads = vec![
        thread(31, "sourcery-ai[bot]", "Same old.", false),
        thread(32, "sourcery-ai[bot]", "Something else.", false),
    ];
    threads.extend_from_slice(more);
    let pull = Pull {
        threads: Value::Array(threads),
        comments: json!([]),
        ..Pull::default()
    };
    serve(server, pull).await;
}

/// A rule that covers the finding 32 by its text.
fn add_rule(setup: &Setup) {
    let rule = "[[rule]]\nid = \"else\"\ndescription = \"Something else.\"\n\
                reply = \"Covered.\"\nexample = \"Something else.\"\n";
    std::fs::write(setup.dir.path().join("rules.toml"), rule).unwrap();
}

#[tokio::test]
async fn reports_what_it_would_do() {
    let server = MockServer::start().await;
    let setup = Setup::new(&server.uri());
    let third = thread(33, "sourcery-ai[bot]", "A third one.", false);
    serve_waiting(&server, &setup, &[third]).await;
    add_rule(&setup);
    // The language model fails: only the same text is a repeat.
    setup.configure("llm = { template = \"command\", command = [\"false\"] }\n");
    let args = [
        "watch",
        "octo/repo#7",
        "--bot",
        "codex",
        "--request",
        "--dry-run",
        "--interval",
        "1",
        "--timeout",
        "3",
    ];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("HEAD {HEAD}"));
    // The model is asked again on each poll, which reports nothing new.
    let (warnings, rest): (Vec<&str>, Vec<&str>) = lines[1..]
        .iter()
        .partition(|l| l.starts_with("WARNING the language model failed"));
    assert!(warnings.len() >= 2, "{text}");
    assert_eq!(
        rest.join("\n") + "\n",
        format!(
            "WOULD_REPEAT 31 src/lib.rs:31 same as 100: Not a bug.\n\
             WOULD_RULE 32 src/lib.rs:32 rule else: Covered.\n\
             FINDING 33 src/lib.rs:33 {}\n\
             WOULD_REQUEST codex comment @codex review\n\
             BOT codex waiting waiting 0/1 -\n\
             TIMEOUT\n",
            url(33)
        )
    );
    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().all(|r| r.method.as_str() == "GET"
        || r.url.path() == "/graphql" && !r.body.windows(8).any(|w| w == b"mutation")));
}

#[tokio::test]
async fn answers_repeats_and_asks_for_reviews() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/pulls/7/comments/31/replies"))
        .and(body_json(json!({ "body": "Same as u100: Not a bug." })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/pulls/7/comments/32/replies"))
        .and(body_json(json!({ "body": "Covered." })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": { "resolveReviewThread": { "thread": { "id": "T31" } } } }),
        ))
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_json(json!({ "body": "@codex review" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    serve_waiting(&server, &setup, &[]).await;
    add_rule(&setup);
    setup.configure("watch.request = true\n");
    let args = ["watch", "octo/repo#7", "--bot", "codex", "--timeout", "0"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             REPEAT 31 src/lib.rs:31 same as 100: Not a bug.\n\
             RULE 32 src/lib.rs:32 rule else: Covered.\n\
             REQUESTED codex comment @codex review\n\
             BOT codex waiting waiting 0/1 -\n\
             TIMEOUT\n"
        )
    );
    let pr: PrRef = "octo/repo#7".parse().unwrap();
    let entries = setup.store().load(&pr).unwrap();
    assert_eq!(entries.last().unwrap().rule.as_deref(), Some("else"));
}

/// `watch` can't tell what is done without the checks, so it asks no bot.
#[tokio::test]
async fn asks_no_bot_if_the_token_may_not_read_checks() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}/check-runs")))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
        .expect(0)
        .mount(&server)
        .await;
    let pull = Pull {
        comments: json!([]),
        ..Pull::default()
    };
    serve(&server, pull).await;
    let setup = Setup::new(&server.uri());
    let args = [
        "watch",
        "octo/repo#7",
        "--bot",
        "codex",
        "--request",
        "--timeout",
        "0",
    ];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.is_err());
    assert!(
        text.contains("ERROR GitHub refused to read the checks"),
        "{text}"
    );
}

/// A thread that can't be resolved is answered once; `watch` waits between
/// polls only until the time is up.
#[tokio::test]
async fn answers_a_repeat_once_if_resolving_fails() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/pulls/7/comments/31/replies"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    serve_waiting(&server, &setup, &[]).await;
    let args = [
        "watch",
        "octo/repo#7",
        "--bot",
        "codex",
        "--timeout",
        "3",
        "--interval",
        "1",
    ];
    let started = std::time::Instant::now();
    let (result, text) = setup.run_out(&args).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
    assert!(result.unwrap_err().is::<NotReady>());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("HEAD {HEAD}"));
    assert!(lines[1].starts_with("ERROR "), "{text}");
    assert_eq!(
        lines[2..].join("\n") + "\n",
        format!(
            "FINDING 32 src/lib.rs:32 {}\n\
             BOT codex waiting waiting 0/1 -\n\
             TIMEOUT\n",
            url(32)
        )
    );
    let pr: PrRef = "octo/repo#7".parse().unwrap();
    let entries = setup.store().load(&pr).unwrap();
    assert_eq!(entries.last().unwrap().id, "31");
}

/// A required bot that declined the head ends the watch: waiting would not
/// help.
#[tokio::test]
async fn stops_when_a_bot_declines() {
    let server = MockServer::start().await;
    serve(
        &server,
        Pull {
            reviews: json!([{ "id": 23, "user": { "login": "sourcery-ai[bot]" },
                              "body": "Sorry, this pull request is too large to review.",
                              "html_url": url(23), "submitted_at": "2026-12-11T12:20:00Z",
                              "commit_id": HEAD, "state": "COMMENTED" }]),
            ..Pull::default()
        },
    )
    .await;
    let setup = Setup::new(&server.uri());
    let (result, text) = setup.run_out(&["watch", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT codex ready clean 1/1 {}\n\
             BOT sourcery waiting declined 0/1 {}\n\
             DECLINED sourcery {}\n",
            url(12),
            url(23),
            url(23)
        )
    );
    // Waived, it does not hold the pull request up.
    let text = setup
        .run(&["watch", "octo/repo#7", "--waive", "sourcery"])
        .await
        .unwrap();
    assert!(text.ends_with("READY\n"), "{text}");
    let (_, text) = setup.run_out(&["--json", "watch", "octo/repo#7"]).await;
    assert!(
        text.ends_with(&format!(
            "{{\"event\":\"declined\",\"bot\":\"sourcery\",\"url\":\"{}\"}}\n",
            url(23)
        )),
        "{text}"
    );
}

/// Closes the pull request after `polls` polls of a watch with `--request`, so
/// a slow machine has as many as a fast one.
async fn serve_closed_after(server: &MockServer, polls: usize) {
    // With `--request`, each poll reads the pull request twice.
    let reads = AtomicUsize::new(0);
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .and(move |_: &Request| reads.fetch_add(1, Ordering::Relaxed) >= 2 * polls)
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": "closed", "head": { "sha": HEAD }, "base": { "ref": "main" },
        })))
        .with_priority(1)
        .mount(server)
        .await;
}

/// A bot that does not answer is asked again after `request.retry_secs`.
#[tokio::test]
async fn asks_again_after_the_retry() {
    let server = MockServer::start().await;
    let setup = Setup::new(&server.uri());
    serve_closed_after(&server, 2).await;
    serve_waiting(&server, &setup, &[]).await;
    add_rule(&setup);
    setup.configure("request.retry_secs = 1\n");
    let args = [
        "watch",
        "octo/repo#7",
        "--bot",
        "codex",
        "--request",
        "--dry-run",
        "--interval",
        "1",
    ];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let asked = text
        .lines()
        .filter(|l| *l == "WOULD_REQUEST codex comment @codex review")
        .count();
    assert_eq!(asked, 2, "{text}");
    assert!(text.ends_with("CLOSED\n"), "{text}");
}

/// A bot under its clean streak is asked once per new result, not again
/// while nothing changed.
#[tokio::test]
async fn asks_once_per_result_under_the_clean_streak() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([codex_clean()])))
        .up_to_n_times(3)
        .with_priority(1)
        .mount(&server)
        .await;
    let mut again = codex_clean();
    again["id"] = json!(13);
    again["html_url"] = json!(url(13));
    again["created_at"] = json!("2026-12-11T12:40:00Z");
    let pull = Pull {
        comments: json!([codex_clean(), again]),
        ..Pull::default()
    };
    serve_closed_after(&server, 6).await;
    serve(&server, pull).await;
    let setup = Setup::new(&server.uri());
    let args = [
        "watch",
        "octo/repo#7",
        "--bot",
        "codex",
        "--clean-streak",
        "codex=3",
        "--request",
        "--dry-run",
        "--interval",
        "0",
    ];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let asked = text
        .lines()
        .filter(|l| *l == "WOULD_REQUEST codex comment @codex review")
        .count();
    assert_eq!(asked, 2, "{text}");
    assert!(text.ends_with("CLOSED\n"), "{text}");
}

/// A pull request behind a base that wants it up to date is reported once.
#[tokio::test]
async fn reports_behind_its_base_once() {
    let server = MockServer::start().await;
    serve(&server, Pull::default()).await;
    serve_behind(&server).await;
    let setup = Setup::new(&server.uri());
    let args = ["watch", "octo/repo#7", "--interval", "0", "--timeout", "1"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(text, format!("HEAD {HEAD}\n{BOTS_DONE}BEHIND\nTIMEOUT\n"));
}

/// Where the repository brings a pull request behind its base up to date
/// by itself, the line says so.
#[tokio::test]
async fn reports_behind_its_base_as_updating() {
    let server = MockServer::start().await;
    let repo = json!({ "full_name": "octo/repo" });
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "head": { "sha": HEAD, "repo": repo }, "base": { "ref": "main", "repo": repo },
            "state": "open"
        })))
        .mount(&server)
        .await;
    serve(&server, Pull::default()).await;
    serve_behind(&server).await;
    let setup = Setup::new(&server.uri());
    setup.configure("\n[ready]\nupdates_branches = true\n");
    let args = ["watch", "octo/repo#7", "--interval", "0", "--timeout", "1"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!("HEAD {HEAD}\n{BOTS_DONE}BEHIND updating\nTIMEOUT\n")
    );
}

/// What `watch` reads, `ready --max-age` shows without asking GitHub.
#[tokio::test]
async fn keeps_what_it_reads_for_other_commands() {
    let server = MockServer::start().await;
    serve(&server, Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.run(&["watch", "octo/repo#7"]).await.unwrap();
    server.reset().await;
    let args = ["ready", "octo/repo#7", "--max-age", "600"];
    let text = setup.run(&args).await.unwrap();
    assert!(text.ends_with("READY\n"), "{text}");
}

/// A pull request that waits for Codex, with nothing to answer.
async fn serve_quiet(server: &MockServer) {
    let pull = Pull {
        threads: json!([]),
        comments: json!([]),
        ..Pull::default()
    };
    serve(server, pull).await;
}

/// How many times the pull request was read.
async fn polls(server: &MockServer) -> usize {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|r| r.method.as_str() == "GET" && r.url.path() == "/repos/octo/repo/pulls/7")
        .count()
}

const WAIT: [&str; 8] = [
    "watch",
    "octo/repo#7",
    "--bot",
    "codex",
    "--interval",
    "60",
    "--timeout",
    "4",
];

#[tokio::test]
async fn looks_again_when_github_tells_of_a_change() {
    let server = MockServer::start().await;
    let setup = Setup::new(&server.uri());
    serve_quiet(&server).await;
    Mock::given(method("POST"))
        .and(path("/event-subscriptions"))
        .and(body_string_contains("https://github.com/octo/repo/pull/7"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": "s1" })))
        .mount(&server)
        .await;
    let events = ": heartbeat\n\nevent: com.github.pull_request.review.submitted.v1\ndata: {}\n\n";
    Mock::given(method("GET"))
        .and(path("/event-subscriptions/s1/events"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(events, "text/event-stream"))
        .mount(&server)
        .await;
    let (result, text) = setup.run_out(&WAIT).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.ends_with("TIMEOUT\n"), "{text}");
    // Each poll reads it twice. Without the events, the next poll would
    // come after a minute.
    assert!(polls(&server).await >= 4);
}

#[tokio::test]
async fn warns_when_github_tells_of_no_changes_only_if_asked() {
    let server = MockServer::start().await;
    let setup = Setup::new(&server.uri());
    serve_quiet(&server).await;
    let refusal = json!({ "message": "Event subscriptions are not enabled for this account" });
    Mock::given(method("POST"))
        .and(path("/event-subscriptions"))
        .respond_with(ResponseTemplate::new(403).set_body_json(refusal))
        .mount(&server)
        .await;
    let (_, text) = setup.run_out(&WAIT).await;
    assert!(!text.contains("WARNING"), "{text}");
    setup.configure("watch.events = \"on\"\n");
    let (_, text) = setup.run_out(&WAIT).await;
    assert!(
        text.contains(
            "WARNING watch only polls: GitHub's event subscriptions are not enabled for this account"
        ),
        "{text}"
    );
    assert!(text.matches("WARNING").count() == 1, "{text}");
}

#[tokio::test]
async fn listens_for_no_changes_when_switched_off() {
    let server = MockServer::start().await;
    let setup = Setup::new(&server.uri());
    serve_quiet(&server).await;
    setup.configure("watch.events = \"off\"\n");
    let args = [
        "watch",
        "octo/repo#7",
        "--bot",
        "codex",
        "--interval",
        "60",
        "--timeout",
        "1",
    ];
    let (result, _) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests
            .iter()
            .all(|r| r.url.path() != "/event-subscriptions")
    );
    // Each poll reads it twice.
    assert_eq!(polls(&server).await, 2);
}

/// A review check that is done without a result is reported once, not at
/// every poll.
#[tokio::test]
async fn warns_once_of_a_check_without_a_result() {
    let server = MockServer::start().await;
    let mut job = run("Claude review", "completed", Some("success"));
    job["id"] = json!(40);
    job["completed_at"] = json!("2026-12-11T12:30:00Z");
    job["app"] = json!({ "slug": "github-actions" });
    serve(
        &server,
        Pull {
            runs: json!([job]),
            ..Pull::default()
        },
    )
    .await;
    let setup = Setup::new(&server.uri());
    setup.configure("watch.interval_secs = 0\n");
    let args = ["watch", "octo/repo#7", "--bot", "claude", "--timeout", "1"];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.is_err());
    let warning = format!(
        "WARNING claude: check \"Claude review\" is done, but there is no result for {HEAD}\n"
    );
    assert_eq!(text.matches(&warning).count(), 1, "{text}");
    assert!(polls(&server).await > 1);
    assert!(text.ends_with("TIMEOUT\n"), "{text}");
}
