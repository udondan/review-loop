//! `gate` against a fake GitHub.

mod common;

use clap::Parser;
use common::{Setup, serve_behind, serve_editors, threads_page};
use review_loop::cli::{self, Cli, Env};
use serde_json::{Value, json};
use wiremock::matchers::{
    body_json, body_string_contains, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "abc123def";
const CONTEXT: &str = "review-loop/ready (main)";

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#c{id}")
}

fn clean(id: u64) -> Value {
    json!({ "id": id, "user": { "login": "chatgpt-codex-connector[bot]" },
            "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
            "html_url": url(id), "created_at": "2026-12-11T12:30:00Z" })
}

fn thread(id: u64) -> Value {
    json!({ "id": format!("T{id}"), "isResolved": false, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": [{
                "databaseId": id, "author": { "login": "sourcery-ai[bot]" }, "body": "finding",
                "url": url(id), "createdAt": "2026-12-11T12:00:00Z",
                "originalCommit": { "oid": HEAD },
            }] } })
}

/// The pull request and what GitHub knows about it.
struct Pull {
    state: &'static str,
    labels: Value,
    comments: Value,
    threads: Value,
    /// The statuses of the head.
    statuses: Value,
    /// The pull requests whose head is the head.
    pulls: Value,
    /// The configuration of the base branch; `None` if there is none.
    config: Option<&'static str>,
    /// Who added which label, oldest first.
    events: Value,
    /// The permission of each login.
    permissions: &'static [(&'static str, &'static str)],
    /// The base after the first read of the pull request, if it changes.
    retarget: Option<&'static str>,
    /// Whether GitHub can merge it; null while it has not computed that.
    mergeable: Value,
    /// Its head: the commit, the branch and the repository.
    head: Value,
    /// The account that opened it.
    user: Value,
}

impl Default for Pull {
    fn default() -> Self {
        Self {
            state: "open",
            labels: json!([]),
            comments: json!([clean(12)]),
            threads: json!([]),
            statuses: json!([]),
            pulls: json!([]),
            config: None,
            events: json!([]),
            permissions: &[],
            retarget: None,
            mergeable: json!(null),
            head: json!({ "sha": HEAD }),
            user: json!(null),
        }
    }
}

async fn serve(pull: Pull) -> MockServer {
    let server = MockServer::start().await;
    let body = |base: &str| {
        json!({ "head": pull.head, "base": { "ref": base, "repo": { "full_name": "octo/repo" } },
                "user": pull.user, "state": pull.state, "labels": pull.labels,
                "mergeable": pull.mergeable })
    };
    let first = Mock::given(method("GET")).and(path("/repos/octo/repo/pulls/7"));
    match pull.retarget {
        Some(base) => {
            first
                .respond_with(ResponseTemplate::new(200).set_body_json(body("main")))
                .up_to_n_times(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/repos/octo/repo/pulls/7"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body(base)))
                .mount(&server)
                .await;
        }
        None => {
            first
                .respond_with(ResponseTemplate::new(200).set_body_json(body("main")))
                .mount(&server)
                .await;
        }
    }
    let contents = Mock::given(method("GET"))
        .and(path("/repos/octo/repo/contents/.github/review-loop.toml"))
        .and(query_param("ref", "main"));
    match pull.config {
        Some(text) => contents.respond_with(ResponseTemplate::new(200).set_body_string(text)),
        None => contents.respond_with(ResponseTemplate::new(404)),
    }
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
        ("pulls/7/reviews", json!([])),
        ("issues/7/events", pull.events),
        (&check_runs, json!({ "check_runs": [] })),
        (&status, json!({ "statuses": pull.statuses })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls"))
        .and(query_param("state", "open"))
        .and(query_param("base", "main"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&pull.pulls))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls"))
        .and(query_param("state", "open"))
        .and(query_param_is_missing("base"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&pull.pulls))
        .mount(&server)
        .await;
    for (login, permission) in pull.permissions {
        Mock::given(method("GET"))
            .and(path(format!(
                "/repos/octo/repo/collaborators/{login}/permission"
            )))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "permission": permission })),
            )
            .mount(&server)
            .await;
    }
    server
}

/// Expects the status `state` with `description` to be written once.
async fn expect_status(server: &MockServer, state: &str, description: &str) {
    Mock::given(method("POST"))
        .and(path(format!("/repos/octo/repo/statuses/{HEAD}")))
        .and(body_json(json!({ "state": state, "context": CONTEXT,
                               "description": description, "target_url": null })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(server)
        .await;
}

/// Expects no status to be written.
async fn expect_none(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path(format!("/repos/octo/repo/statuses/{HEAD}")))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(server)
        .await;
}

/// A pull request every required bot is done with gets `success`.
#[tokio::test]
async fn success_when_ready() {
    let server = serve(Pull::default()).await;
    expect_status(&server, "success", "Every required bot is done").await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["gate", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             BOT codex ready clean 1/1 {}\n\
             READY\n\
             GATE success written {CONTEXT} Every required bot is done\n",
            url(12)
        )
    );
}

/// The gate leaves the checks out: it is one of them.
#[tokio::test]
async fn ignores_the_checks() {
    let server = serve(Pull {
        statuses: json!([{ "context": "lint", "state": "failure", "target_url": null }]),
        ..Pull::default()
    })
    .await;
    expect_status(&server, "success", "Every required bot is done").await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["gate", "octo/repo#7"]).await.unwrap();
    assert!(
        text.ends_with(
            "GATE success written review-loop/ready (main) Every required bot is done\n"
        ),
        "{text}"
    );
}

/// What the pull request waits for is the description of `pending`.
#[tokio::test]
async fn pending_says_what_it_waits_for() {
    let server = serve(Pull {
        threads: json!([thread(31)]),
        ..Pull::default()
    })
    .await;
    expect_status(
        &server,
        "pending",
        "Waiting for codex (1/2), gemini (0/1); 1 open thread",
    )
    .await;
    let setup = Setup::new(&server.uri());
    let args = [
        "gate",
        "octo/repo#7",
        "--bot",
        "codex,gemini",
        "--clean-streak",
        "codex=2",
    ];
    setup.run(&args).await.unwrap();
}

/// A conflict keeps it pending, though every bot is done.
#[tokio::test]
async fn pending_with_a_conflict() {
    let server = serve(Pull {
        mergeable: json!(false),
        ..Pull::default()
    })
    .await;
    expect_status(&server, "pending", "Merge conflict").await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// Open threads alone keep it pending, and a status can link somewhere.
#[tokio::test]
async fn pending_while_threads_are_open() {
    let server = serve(Pull {
        threads: json!([thread(31), thread(32)]),
        ..Pull::default()
    })
    .await;
    Mock::given(method("POST"))
        .and(path(format!("/repos/octo/repo/statuses/{HEAD}")))
        .and(body_json(
            json!({ "state": "pending", "context": "gate/main",
                               "description": "2 open threads",
                               "target_url": "https://ci.example/run/1" }),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let args = [
        "gate",
        "octo/repo#7",
        "--context",
        "gate/{base}",
        "--target-url",
        "https://ci.example/run/1",
        "--bot",
        "codex",
    ];
    setup.run(&args).await.unwrap();
}

/// No bot reviewed the pull request yet.
#[tokio::test]
async fn pending_without_a_bot() {
    let server = serve(Pull {
        comments: json!([]),
        ..Pull::default()
    })
    .await;
    expect_status(&server, "pending", "No bot has reviewed it yet").await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// A bot that declined to review the head fails the gate, unless it is
/// waived. The configuration of the base branch may describe its results.
#[tokio::test]
async fn failure_when_a_bot_declined() {
    let server = serve(Pull {
        comments: json!([clean(12), { "id": 13, "user": { "login": "plain[bot]" },
            "body": "skipped", "html_url": url(13), "created_at": "2026-12-11T12:31:00Z" }]),
        config: Some(
            "[bots.plain]\nlogins = [\"plain[bot]\"]\n\
             outcome = [{ in = \"issue_comments\", when = { body_regex = \"skipped\" }, \
             state = \"declined\" }]\n",
        ),
        ..Pull::default()
    })
    .await;
    expect_status(&server, "failure", "Declined to review: plain").await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// The gate waits for the bots of `ready.bots` of the base branch, and for
/// each bot a label of someone with write access switches on.
#[tokio::test]
async fn waits_for_the_bots_of_the_repository_and_its_labels() {
    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\", \"gemini\"]\n"),
        labels: json!([{ "name": "rlp:sourcery:on" }]),
        events: json!([{ "event": "labeled", "actor": { "login": "owner" },
                         "label": { "name": "rlp:sourcery:on" } }]),
        permissions: &[("owner", "write")],
        ..Pull::default()
    })
    .await;
    expect_status(
        &server,
        "pending",
        "Waiting for gemini (0/1), sourcery (0/1)",
    )
    .await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// An off label counts only if someone with write access added it last.
#[tokio::test]
async fn off_labels_need_write_access() {
    let events = json!([
        { "event": "labeled", "actor": { "login": "triager" }, "label": { "name": "rlp:gemini:off" } },
        { "event": "labeled", "actor": { "login": "triager" }, "label": { "name": "rlp:codex:off" } },
        { "event": "unlabeled", "actor": { "login": "triager" }, "label": { "name": "rlp:codex:off" } },
        { "event": "labeled", "actor": { "login": "dependabot[bot]" }, "label": { "name": "rlp:codex:off" } },
        { "event": "labeled", "actor": { "login": "owner" }, "label": { "name": "rlp:sourcery:off" } },
        { "event": "labeled", "actor": null, "label": { "name": "rlp:copilot:off" } },
        { "event": "assigned", "actor": { "login": "owner" } },
    ]);
    let server = serve(Pull {
        labels: json!([{ "name": "bug" }, { "name": "rlp:gemini:off" },
                       { "name": "rlp:codex:off" }, { "name": "rlp:sourcery:off" },
                       { "name": "rlp:copilot:off" }, { "name": "rlp:cursor:off" }]),
        events,
        permissions: &[
            ("triager", "triage"),
            ("owner", "admin"),
            ("dependabot%5Bbot%5D", "write"),
        ],
        ..Pull::default()
    })
    .await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    let args = [
        "gate",
        "octo/repo#7",
        "--dry-run",
        "--bot",
        "codex,gemini,sourcery,copilot,cursor",
    ];
    let text = setup.run(&args).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             WARNING rlp:gemini:off switches nothing: no one with write access added it\n\
             WARNING rlp:codex:off switches off codex, which the pull request waits for otherwise\n\
             WARNING rlp:sourcery:off switches off sourcery, which the pull request waits for \
             otherwise\n\
             WARNING rlp:copilot:off switches nothing: no one with write access added it\n\
             WARNING rlp:cursor:off switches nothing: no one with write access added it\n\
             BOT codex waived clean 1/1 {}\n\
             BOT copilot waiting waiting 0/1 -\n\
             BOT cursor waiting waiting 0/1 -\n\
             BOT gemini waiting waiting 0/1 -\n\
             BOT sourcery waived waiting 0/1 -\n\
             NOT_READY\n\
             GATE pending dry_run {CONTEXT} Waiting for copilot (0/1), cursor (0/1), gemini (0/1)\n",
            url(12)
        )
    );
}

/// A label of someone who isn't a collaborator waives nothing.
#[tokio::test]
async fn off_labels_of_strangers_dont_count() {
    let server = serve(Pull {
        labels: json!([{ "name": "rlp:gemini:off" }]),
        events: json!([{ "event": "labeled", "actor": { "login": "stranger" },
                         "label": { "name": "rlp:gemini:off" } }]),
        ..Pull::default()
    })
    .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/collaborators/stranger/permission"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let args = ["gate", "octo/repo#7", "--dry-run", "--bot", "gemini"];
    let text = setup.run(&args).await.unwrap();
    assert!(
        text.contains("BOT gemini waiting waiting 0/1 -\n"),
        "{text}"
    );
}

/// Another open pull request to the same base with the same head shares
/// the status, so it stays pending.
#[tokio::test]
async fn pending_while_another_pull_request_has_the_head() {
    let pull = |number: u64, state: &str, head: &str, base: &str| json!({ "number": number, "state": state, "head": { "sha": head }, "base": { "ref": base } });
    let server = serve(Pull {
        pulls: json!([
            pull(7, "open", HEAD, "main"),
            pull(8, "closed", HEAD, "main"),
            pull(9, "open", "other", "main"),
            pull(10, "open", HEAD, "release"),
            pull(11, "open", HEAD, "main"),
        ]),
        ..Pull::default()
    })
    .await;
    expect_status(
        &server,
        "pending",
        "#7, #11 have the same head; one status can't tell them apart",
    )
    .await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// A context without the base is shared with the pull requests to other bases.
#[tokio::test]
async fn a_context_without_the_base_is_shared_by_every_base() {
    let pull = |number: u64, base: &str| json!({ "number": number, "state": "open", "head": { "sha": HEAD }, "base": { "ref": base } });
    let server = serve(Pull {
        pulls: json!([pull(7, "main"), pull(10, "release")]),
        ..Pull::default()
    })
    .await;
    Mock::given(method("POST"))
        .and(path(format!("/repos/octo/repo/statuses/{HEAD}")))
        .and(body_json(
            json!({ "context": "ready", "state": "pending", "target_url": null,
            "description": "#7, #10 have the same head; one status can't tell them apart" }),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    setup
        .run(&["gate", "octo/repo#7", "--context", "ready"])
        .await
        .unwrap();
}

/// A status that a later run wrote while this one was reading stays.
#[tokio::test]
async fn leaves_a_newer_status() {
    let server = serve(Pull {
        statuses: json!([
            { "context": "other", "state": "success", "target_url": null },
            { "context": CONTEXT, "state": "pending", "description": "Waiting",
              "target_url": null, "created_at": "2999-01-01T00:00:00Z" },
        ]),
        ..Pull::default()
    })
    .await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["gate", "octo/repo#7"]).await.unwrap();
    assert!(
        text.ends_with(&format!(
            "GATE success stale {CONTEXT} Every required bot is done\n"
        )),
        "{text}"
    );
}

/// The same status isn't written again, even with another link; an older
/// different one is.
#[tokio::test]
async fn writes_only_changes() {
    let server = serve(Pull {
        statuses: json!([{ "context": CONTEXT, "state": "success",
                           "description": "Every required bot is done",
                           "target_url": "https://example.com/runs/1", "created_at": "2026-12-11T13:00:00Z" }]),
        ..Pull::default()
    })
    .await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["gate", "octo/repo#7"]).await.unwrap();
    assert!(
        text.ends_with("unchanged review-loop/ready (main) Every required bot is done\n"),
        "{text}"
    );

    let server = serve(Pull {
        statuses: json!([{ "context": CONTEXT, "state": "pending", "description": "Waiting",
                           "target_url": null, "created_at": "2026-12-11T13:00:00Z" }]),
        ..Pull::default()
    })
    .await;
    expect_status(&server, "success", "Every required bot is done").await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// A closed pull request gets no status.
#[tokio::test]
async fn nothing_for_a_closed_pull_request() {
    let server = serve(Pull {
        state: "closed",
        ..Pull::default()
    })
    .await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&["gate", "octo/repo#7"]).await.unwrap();
    assert_eq!(text, format!("GATE - closed {HEAD}\n"));
    let json = setup.run(&["--json", "gate", "octo/repo#7"]).await.unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        json,
        json!({ "outcome": "closed", "sha": HEAD, "status": null, "readiness": null })
    );
}

/// The JSON output has the status and the readiness.
#[tokio::test]
async fn prints_json() {
    let server = serve(Pull::default()).await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["--json", "gate", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["outcome"], "dry_run");
    assert_eq!(json["sha"], HEAD);
    assert_eq!(
        json["status"],
        json!({ "context": CONTEXT, "state": "success",
                "description": "Every required bot is done", "target_url": null })
    );
    assert_eq!(json["readiness"]["ready"], true);
}

/// The configuration of the base branch may set `ready`, but nothing about
/// what rlp runs; the checkout's configuration doesn't count.
#[tokio::test]
async fn reads_the_configuration_of_the_base_branch() {
    let server = serve(Pull {
        config: Some("ready.off_label = \"skip-{bot}\"\n"),
        labels: json!([{ "name": "skip-gemini" }]),
        events: json!([{ "event": "labeled", "actor": { "login": "owner" },
                         "label": { "name": "skip-gemini" } }]),
        permissions: &[("owner", "write")],
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    // The gate never reads the configuration of a checkout.
    std::fs::create_dir_all(setup.dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(setup.dir.path().join(".github")).unwrap();
    std::fs::write(
        setup.dir.path().join(".github/review-loop.toml"),
        "llm.template = \"command\"\n",
    )
    .unwrap();
    let args = ["gate", "octo/repo#7", "--dry-run", "--bot", "gemini"];
    let text = setup.run(&args).await.unwrap();
    assert!(text.contains("BOT gemini waived waiting 0/1 -\n"), "{text}");

    let server = serve(Pull {
        config: Some("forge.github.api_url = \"https://evil.example\"\n"),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let err = setup.run(&["gate", "octo/repo#7"]).await.unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        ".github/review-loop.toml of main: `forge` can't be set in a repository; \
         only bots, replies and ready can"
    );
}

/// A pull request retargeted while the gate read the configuration of its
/// old base gets no status of that configuration.
#[tokio::test]
async fn fails_when_the_base_changes() {
    let server = serve(Pull {
        retarget: Some("release"),
        ..Pull::default()
    })
    .await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    let err = setup.run(&["gate", "octo/repo#7"]).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "the base of octo/repo#7 changed from main to release; run the gate again"
    );
}

/// Some bots report only in check runs, so the gate fails without them.
#[tokio::test]
async fn fails_without_the_checks() {
    let server = serve(Pull::default()).await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/repo/commits/{HEAD}/check-runs")))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({ "message": "Resource not accessible by integration" })),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    expect_none(&server).await;
    let setup = Setup::new(&server.uri());
    assert!(setup.run(&["gate", "octo/repo#7"]).await.is_err());
}

/// A twin keeps the status pending even when a bot declined: it is the
/// twin's status as well.
#[tokio::test]
async fn a_twin_comes_before_a_declined_bot() {
    let server = serve(Pull {
        comments: json!([clean(12), { "id": 13, "user": { "login": "plain[bot]" },
            "body": "skipped", "html_url": url(13), "created_at": "2026-12-11T12:31:00Z" }]),
        config: Some(
            "[bots.plain]\nlogins = [\"plain[bot]\"]\n\
             outcome = [{ in = \"issue_comments\", when = { body_regex = \"skipped\" }, \
             state = \"declined\" }]\n",
        ),
        pulls: json!([{ "number": 8, "state": "open", "head": { "sha": HEAD },
                        "base": { "ref": "main" } }]),
        ..Pull::default()
    })
    .await;
    expect_status(
        &server,
        "pending",
        "#7, #8 have the same head; one status can't tell them apart",
    )
    .await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// The configuration of the base branch may waive a bot for pull requests
/// from forks; the other bots still count for them.
#[tokio::test]
async fn waives_a_bot_for_forks() {
    let config = "[bots.gemini.ready]\nwaive_forks = true\n";
    let head = |repo: &str| json!({ "sha": HEAD, "ref": "topic", "repo": { "full_name": repo } });
    let args = ["gate", "octo/repo#7", "--dry-run", "--bot", "codex,gemini"];
    let server = serve(Pull {
        config: Some(config),
        head: head("fork/repo"),
        ..Pull::default()
    })
    .await;
    let text = Setup::new(&server.uri()).run(&args).await.unwrap();
    assert!(
        text.contains("BOT codex ready clean 1/1 https://github.com/octo/repo/pull/7#c12\nBOT gemini waived waiting 0/1 -\nREADY\n"),
        "{text}"
    );
    let server = serve(Pull {
        config: Some(config),
        head: head("octo/repo"),
        ..Pull::default()
    })
    .await;
    let text = Setup::new(&server.uri()).run(&args).await.unwrap();
    assert!(
        text.contains("BOT gemini waiting waiting 0/1 -\nNOT_READY\n"),
        "{text}"
    );
}

/// The configuration of the base branch may waive every bot for the pull
/// requests of an author or from a branch of the repository.
#[tokio::test]
async fn waives_by_author_or_branch() {
    let config = "ready.waive_authors = [\"renovate[bot]\"]\n\
                  ready.waive_branches = [\"release-please--*\"]\n";
    let server = serve(Pull {
        config: Some(config),
        user: json!({ "login": "renovate[bot]" }),
        ..Pull::default()
    })
    .await;
    expect_status(&server, "success", "Every required bot is done").await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "gate", "octo/repo#7", "--bot", "gemini"];
    let json: Value = serde_json::from_str(&setup.run(&args).await.unwrap()).unwrap();
    assert_eq!(json["readiness"]["waiver"], "author renovate[bot]");
    assert_eq!(json["readiness"]["bots"][0]["waived"], true);

    let branch = |repo: &str| {
        json!({ "sha": HEAD, "ref": "release-please--branches--main",
                "repo": { "full_name": repo } })
    };
    let server = serve(Pull {
        config: Some(config),
        head: branch("Octo/Repo"),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = ["gate", "octo/repo#7", "--dry-run", "--bot", "gemini"];
    let text = setup.run(&args).await.unwrap();
    assert!(
        text.contains("BOT gemini waived waiting 0/1 -\nREADY\n"),
        "{text}"
    );

    // A fork names its branches as it likes.
    let server = serve(Pull {
        config: Some(config),
        head: branch("fork/repo"),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let text = setup.run(&args).await.unwrap();
    assert!(
        text.contains("BOT gemini waiting waiting 0/1 -\nNOT_READY\n"),
        "{text}"
    );

    // A waived pull request needs no bot at all.
    let server = serve(Pull {
        config: Some(config),
        head: branch("octo/repo"),
        comments: json!([]),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "gate", "octo/repo#7", "--dry-run"];
    let json: Value = serde_json::from_str(&setup.run(&args).await.unwrap()).unwrap();
    assert_eq!(
        json["readiness"]["waiver"],
        "branch release-please--branches--main"
    );
    assert_eq!(json["readiness"]["bots"], json!([]));
    assert_eq!(json["readiness"]["ready"], true);
}

/// Expects `/gemini review` to be posted `times` times, as comment `id`.
async fn expect_ask(server: &MockServer, times: u64, id: u64) {
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_json(json!({ "body": "/gemini review" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": id })))
        .expect(times)
        .mount(server)
        .await;
}

/// With `--request`, the gate asks the bots it waits for, after the status.
#[tokio::test]
async fn requests_the_bots_it_waits_for() {
    let server = serve(Pull::default()).await;
    expect_status(&server, "pending", "Waiting for gemini (0/1)").await;
    expect_ask(&server, 1, 99).await;
    let setup = Setup::new(&server.uri());
    let args = ["gate", "octo/repo#7", "--bot", "codex,gemini", "--request"];
    let text = setup.run(&args).await.unwrap();
    assert!(
        text.ends_with(&format!(
            "NOT_READY\n\
             REQUESTED gemini comment /gemini review\n\
             GATE pending written {CONTEXT} Waiting for gemini (0/1)\n"
        )),
        "{text}"
    );

    // --dry-run asks nobody; without --request nothing is asked.
    let server = serve(Pull::default()).await;
    expect_status(&server, "pending", "Waiting for gemini (0/1)").await;
    expect_ask(&server, 0, 99).await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "gate", "octo/repo#7", "--bot", "codex,gemini"];
    let json: Value = serde_json::from_str(&setup.run(&args).await.unwrap()).unwrap();
    assert_eq!(json.get("requested"), None);
    let args = [
        "--json",
        "gate",
        "octo/repo#7",
        "--bot",
        "codex,gemini",
        "--request",
        "--dry-run",
    ];
    let json: Value = serde_json::from_str(&setup.run(&args).await.unwrap()).unwrap();
    assert_eq!(
        json["requested"],
        json!([{ "bot": "gemini", "result": "would_request", "detail": "comment /gemini review" }])
    );
}

/// With a token for the requests, only they are made with it: the status
/// keeps the author that branch protection may insist on.
#[tokio::test]
async fn requests_with_a_token_of_its_own() {
    let posts = |url: String, token: &str| {
        Mock::given(method("POST"))
            .and(path(url))
            .and(header("authorization", format!("Bearer {token}")))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
    };
    let run = async |args: &[&str], asks: u64, with: &str| {
        let server = serve(Pull::default()).await;
        posts(format!("/repos/octo/repo/statuses/{HEAD}"), "test-token")
            .expect(1)
            .mount(&server)
            .await;
        posts("/repos/octo/repo/issues/7/comments".into(), with)
            .expect(asks)
            .mount(&server)
            .await;
        let setup = Setup::new(&server.uri());
        let env = Env {
            request_token: Some("user-token".into()),
            ..setup.env()
        };
        let config = setup.dir.path().join("config.toml");
        let mut all = vec!["rlp", "--config", config.to_str().unwrap()];
        all.extend_from_slice(&["gate", "octo/repo#7", "--bot", "codex,gemini"]);
        all.extend_from_slice(args);
        let mut out = Vec::new();
        cli::execute(&Cli::try_parse_from(all).unwrap(), &env, &mut out)
            .await
            .unwrap();
        String::from_utf8(out).unwrap()
    };
    let text = run(&["--request"], 1, "user-token").await;
    assert!(text.contains("REQUESTED gemini"), "{text}");
    // Without --request, the token asks nobody.
    let text = run(&[], 0, "user-token").await;
    assert!(!text.contains("REQUESTED"), "{text}");
}

/// A waived bot or a ready pull request asks nobody.
#[tokio::test]
async fn requests_no_waived_bot() {
    let server = serve(Pull::default()).await;
    expect_status(&server, "success", "Every required bot is done").await;
    expect_ask(&server, 0, 99).await;
    let setup = Setup::new(&server.uri());
    let args = [
        "gate",
        "octo/repo#7",
        "--bot",
        "codex,gemini",
        "--waive",
        "gemini",
        "--request",
    ];
    let text = setup.run(&args).await.unwrap();
    assert!(text.contains("READY\nGATE success"), "{text}");
}

/// A bot an on label switches on but `--waive` waives is not asked.
#[tokio::test]
async fn requests_no_waived_bot_an_on_label_switches_on() {
    let server = serve(Pull {
        labels: json!([{ "name": "rlp:gemini:on" }]),
        events: json!([{ "event": "labeled", "actor": { "login": "owner" },
                         "label": { "name": "rlp:gemini:on" } }]),
        permissions: &[("owner", "write")],
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = [
        "gate",
        "octo/repo#7",
        "--bot",
        "codex,sourcery",
        "--waive",
        "gemini",
        "--request",
        "--dry-run",
    ];
    let text = setup.run(&args).await.unwrap();
    assert!(text.contains("sourcery"), "{text}");
    assert!(!text.contains("REQUEST gemini"), "{text}");
}

/// Of two runs that ask at the same time, the later one takes its comment
/// back.
#[tokio::test]
async fn asks_once_when_runs_overlap() {
    let server = serve(Pull::default()).await;
    // `ready` and `request` read the comments before the request; the read
    // after it finds the comment of the other run.
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([clean(12)])))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    // Both were written a moment ago.
    let now = jiff::Timestamp::now().to_string();
    let ask = |id: u64| {
        json!({ "id": id, "user": { "login": "owner" }, "body": "/gemini review",
                "html_url": url(id), "created_at": now })
    };
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            clean(12),
            ask(98),
            ask(99)
        ])))
        .with_priority(2)
        .mount(&server)
        .await;
    expect_status(&server, "pending", "Waiting for gemini (0/1)").await;
    expect_ask(&server, 1, 99).await;
    Mock::given(method("DELETE"))
        .and(path("/repos/octo/repo/issues/comments/99"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let args = ["gate", "octo/repo#7", "--bot", "codex,gemini", "--request"];
    let text = setup.run(&args).await.unwrap();
    assert!(text.contains("SKIPPED gemini requested\nGATE"), "{text}");
}

/// A bot whose clean streak lacks a review is asked again, unless it was
/// asked since its latest result.
#[tokio::test]
async fn requests_the_rest_of_a_clean_streak() {
    let ask = |at: &str| {
        json!({ "id": 40, "user": { "login": "owner" }, "body": "@codex review",
                "html_url": url(40), "created_at": at })
    };
    let args = [
        "gate",
        "octo/repo#7",
        "--clean-streak",
        "codex=2",
        "--request",
        "--dry-run",
    ];
    // Asked before its result: ask again.
    let server = serve(Pull {
        comments: json!([ask("2026-12-11T12:10:00Z"), clean(12)]),
        ..Pull::default()
    })
    .await;
    let text = Setup::new(&server.uri()).run(&args).await.unwrap();
    assert!(
        text.contains("WOULD_REQUEST codex comment @codex review\n"),
        "{text}"
    );
    // Asked after it: wait.
    let server = serve(Pull {
        comments: json!([clean(12), ask("2026-12-11T12:40:00Z")]),
        ..Pull::default()
    })
    .await;
    // The request is older than the retry: no retry here.
    let setup = Setup::new(&server.uri());
    setup.configure("request.retry_secs = 0\n");
    let text = setup.run(&args).await.unwrap();
    assert!(text.contains("SKIPPED codex requested\n"), "{text}");
    // Enough reviews: done.
    let server = serve(Pull::default()).await;
    let args = [
        "gate",
        "octo/repo#7",
        "--request",
        "--dry-run",
        "--bot",
        "codex,gemini",
    ];
    let text = Setup::new(&server.uri()).run(&args).await.unwrap();
    assert!(!text.contains("codex comment"), "{text}");
}

/// A pull request behind a base that wants it up to date stays pending.
#[tokio::test]
async fn pending_while_behind_its_base() {
    let server = serve(Pull::default()).await;
    serve_behind(&server).await;
    expect_status(&server, "pending", "Behind its base branch").await;
    let setup = Setup::new(&server.uri());
    setup.run(&["gate", "octo/repo#7"]).await.unwrap();
}

/// A bot gets at least one review: the gate refuses a limit of 0.
#[tokio::test]
async fn refuses_no_reviews() {
    let setup = Setup::new("http://127.0.0.1:9");
    let args = ["gate", "octo/repo#7", "--max-reviews", "codex=0"];
    let err = setup.run(&args).await.unwrap_err();
    assert!(
        err.to_string().contains("max_reviews must be at least 1"),
        "{err}"
    );
}
