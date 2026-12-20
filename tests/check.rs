//! `check` against a fake GitHub, with a language model played by `cat`.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::{Setup, serve_editors, threads_page};
use review_loop::matcher::{
    Candidate, CommandBackend, FindingText, LlmBackend, MatchRequest, MatchResponse,
};
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, VERSION};
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, body_string_contains, method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PR: &str = "octo/repo#7";

fn llm_fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/llm")
        .join(name)
        .to_str()
        .unwrap()
        .to_owned()
}

fn url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#discussion_r{id}")
}

fn comment(id: u64, login: &str, body: &str) -> Value {
    json!({
        "databaseId": id, "author": { "login": login }, "body": body, "url": url(id),
        "createdAt": "2026-12-11T12:00:00Z", "originalCommit": { "oid": "c0ffee" },
    })
}

fn thread(id: u64, resolved: bool, login: &str, body: &str) -> Value {
    json!({ "id": format!("T{id}"), "isResolved": resolved, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": [comment(id, login, body)] } })
}

fn issue_comment(id: u64, login: &str, body: &str) -> Value {
    json!({ "id": id, "user": { "login": login }, "body": body, "html_url": url(id),
            "created_at": "2026-12-11T12:00:00Z" })
}

fn review_url(id: u64) -> String {
    format!("https://github.com/octo/repo/pull/7#pullrequestreview-{id}")
}

fn review(id: u64, login: &str, body: &str) -> Value {
    json!({ "id": id, "user": { "login": login }, "body": body, "html_url": review_url(id),
            "submitted_at": "2026-12-11T12:00:00Z", "commit_id": "c0ffee" })
}

fn entry(id: &str, kind: Kind, finding: &str, reason: &str, same_as: Option<&str>) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind,
        bot: Some("codex".into()),
        author: "chatgpt-codex-connector[bot]".into(),
        url: format!("u{id}"),
        path: Some("src/old.rs".into()),
        line: Some(1),
        commit: Some("old".into()),
        finding: finding.into(),
        reason: Some(reason.into()),
        fixed_sha: None,
        same_as: same_as.map(Into::into),
        rule: None,
        at: "2026-12-11T10:00:00Z".parse().unwrap(),
    }
}

/// Rejected 100 and 101 are the candidates; 102 repeats 100 and 5 is fixed.
/// On the pull request, 1 (open, same text as 100), 2 (open, same meaning as
/// 101), 6 (open, new) and the conversation comment 8 (same text as 100) are
/// findings to check. 3 is resolved, 4 and 9 are by people, 5 is recorded and
/// 7 is a status message. The comment 11 holds one finding, 11.1. The review 20 holds two findings: 20.1 (same text
/// as 100) and 20.2 (new); the review 21 holds none.
async fn start(llm: &str) -> (MockServer, Setup) {
    let server = MockServer::start().await;
    serve_editors(&server, &[], &[]).await;
    let setup = Setup::new(&server.uri());
    let config = setup.dir.path().join("config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{text}{llm}\n")).unwrap();
    let pr: PrRef = PR.parse().unwrap();
    let store = setup.store();
    for e in [
        entry(
            "100",
            Kind::Rejected,
            "**P2** Bug here.",
            "Deliberate.",
            None,
        ),
        entry(
            "101",
            Kind::Rejected,
            "Missing timeout on the HTTP client.",
            "Has one.",
            None,
        ),
        entry(
            "102",
            Kind::Rejected,
            "Bug here, again.",
            "Deliberate.",
            Some("100"),
        ),
        entry("5", Kind::Fixed, "Fixed one.", "", None),
        entry("103", Kind::Rejected, "<!-- empty -->", "Nothing.", None),
    ] {
        store.append(&pr, &e).unwrap();
    }
    let codex = "chatgpt-codex-connector";
    let threads = json!([
        thread(1, false, codex, "<!-- v2 -->**P2**  Bug\n here."),
        thread(2, false, codex, "The client has no timeout."),
        thread(3, true, codex, "Bug here."),
        thread(4, false, "someone", "Bug here."),
        thread(5, false, codex, "Fixed one."),
        thread(6, false, codex, "Something new."),
        thread(10, false, codex, "<!-- only a marker -->"),
    ]);
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&threads, None)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            issue_comment(
                7,
                "chatgpt-codex-connector[bot]",
                "Codex Review: Didn't find any major issues."
            ),
            issue_comment(8, "coderabbitai[bot]", "**p2** BUG here. <!-- x -->"),
            issue_comment(9, "someone", "Bug here."),
            issue_comment(
                11,
                "coderabbitai[bot]",
                "<!-- coderabbit-collapsed-overflow -->\n<details>\n\
                 <summary>src/c.rs: 1</summary><blockquote>\n\n\
                 `5-5`: **Minor**\n\nSomething else.\n\n<!-- cr-comment -->\n\
                 </blockquote></details>"
            ),
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7/reviews"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            review(
                20,
                "claude[bot]",
                "**Additional findings** (outside the current diff)\n\
                 - 🟡 `src/a.rs:3` — **P2** Bug here.\n\
                 - `src/b.rs` — Totally new.\n"
            ),
            review(21, codex, "Nothing to split."),
            review(
                24,
                "user-1",
                "**Additional findings**\n- `src/e.rs` — From a person.\n"
            ),
            json!({ "id": 22, "user": null, "body": "Pending.", "html_url": review_url(22),
                    "submitted_at": null, "commit_id": null }),
            json!({ "id": 23, "user": { "login": "claude[bot]" }, "html_url": review_url(23),
                    "body": "**Additional findings**\n- `src/d.rs` — Dismissed.\n",
                    "submitted_at": "2026-12-11T12:00:00Z", "commit_id": "c0ffee",
                    "state": "DISMISSED" }),
        ])))
        .mount(&server)
        .await;
    (server, setup)
}

fn command_llm(argv: &[&str], pointer: &str) -> String {
    format!("llm = {{ template = \"command\", command = {argv:?}, output_pointer = {pointer:?} }}")
}

/// Nothing is written to the pull request.
async fn expect_no_writes(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path_regex("^/repos/"))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(server)
        .await;
}

#[tokio::test]
async fn answers_repeats_by_text_and_meaning() {
    let llm = command_llm(
        &["cat", &llm_fixture("claude-envelope.json")],
        "/structured_output",
    );
    let (server, setup) = start(&llm).await;
    for (id, body) in [
        (1, "Same as u100: Deliberate."),
        (2, "Same as u101: Has one."),
    ] {
        Mock::given(method("POST"))
            .and(path(format!(
                "/repos/octo/repo/pulls/7/comments/{id}/replies"
            )))
            .and(body_partial_json(json!({ "body": body })))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
            .expect(1)
            .mount(&server)
            .await;
    }
    for thread in ["T1", "T2"] {
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("resolveReviewThread"))
            .and(body_partial_json(json!({ "variables": { "id": thread } })))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({ "data": { "resolveReviewThread": { "thread": { "id": thread } } } }),
            ))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_partial_json(
            json!({ "body": format!("{}\n\nSame as u100: Deliberate.", url(8)) }),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 98 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/comments"))
        .and(body_partial_json(json!({ "body": format!(
            "{}\n\n> **P2** Bug here.\n\nSame as u100: Deliberate.",
            review_url(20)
        ) })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 97 })))
        .expect(1)
        .mount(&server)
        .await;

    let out = setup.run(&["check", PR]).await.unwrap();
    assert_eq!(
        out,
        "REPEAT 1 src/lib.rs:1 same as 100: Deliberate.\n\
         REPEAT 2 src/lib.rs:2 same as 101: Has one.\n\
         NEW 6 src/lib.rs:6\n\
         NEW 10 src/lib.rs:10\n\
         REPEAT 8 - same as 100: Deliberate.\n\
         NEW 11.1 src/c.rs:5\n\
         REPEAT 20.1 src/a.rs:3 same as 100: Deliberate.\n\
         NEW 20.2 src/b.rs\n"
    );
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    let added: Vec<_> = entries[5..]
        .iter()
        .map(|e| {
            (
                e.id.as_str(),
                e.same_as.as_deref(),
                e.reason.as_deref(),
                e.source,
            )
        })
        .collect();
    assert_eq!(
        added,
        [
            ("1", Some("100"), Some("Deliberate."), Source::Thread),
            ("2", Some("101"), Some("Has one."), Source::Thread),
            ("8", Some("100"), Some("Deliberate."), Source::IssueComment),
            ("20.1", Some("100"), Some("Deliberate."), Source::ReviewBody),
        ]
    );
    let part = entries.last().unwrap();
    assert_eq!(
        (part.path.as_deref(), part.line, part.finding.as_str()),
        (Some("src/a.rs"), Some(3), "**P2** Bug here.")
    );
    assert!(entries[5..].iter().all(|e| e.kind == Kind::Rejected));

    // Everything is recorded now: nothing is left to check but 6.
    let out = setup.run(&["check", PR]).await.unwrap();
    assert_eq!(
        out,
        "NEW 6 src/lib.rs:6\nNEW 10 src/lib.rs:10\nNEW 11.1 src/c.rs:5\nNEW 20.2 src/b.rs\n"
    );
}

#[tokio::test]
async fn a_dry_run_writes_nothing() {
    let llm = command_llm(&["cat", &llm_fixture("text-result.json")], "/result");
    let (server, setup) = start(&llm).await;
    expect_no_writes(&server).await;
    let out = setup
        .run(&["--json", "check", PR, "--dry-run"])
        .await
        .unwrap();
    let lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let verdicts: Vec<_> = lines
        .iter()
        .map(|l| {
            (
                l["verdict"].as_str().unwrap(),
                l["id"].as_str().unwrap(),
                l["same_as"].clone(),
            )
        })
        .collect();
    assert_eq!(
        verdicts,
        [
            ("would_repeat", "1", json!("100")),
            ("would_repeat", "2", json!("101")),
            ("new", "6", Value::Null),
            ("new", "10", Value::Null),
            ("would_repeat", "8", json!("100")),
            ("new", "11.1", Value::Null),
            ("would_repeat", "20.1", json!("100")),
            ("new", "20.2", Value::Null),
        ]
    );
    assert_eq!(lines[0]["why"], "same text");
    assert_eq!(lines[1]["why"], "Same timeout.");
    assert_eq!(lines[1]["url"], url(2));
    assert_eq!(setup.store().load(&PR.parse().unwrap()).unwrap().len(), 5);

    let out = setup
        .run(&["check", PR, "--dry-run", "2", "2"])
        .await
        .unwrap();
    assert_eq!(out, "WOULD_REPEAT 2 src/lib.rs:2 same as 101: Has one.\n");
}

/// A finding that another command answers while the model compares it is
/// not answered a second time.
#[tokio::test]
async fn leaves_findings_answered_meanwhile() {
    let scripts = tempfile::TempDir::new().unwrap();
    let script = scripts.path().join("model.sh");
    let llm = command_llm(&["sh", script.to_str().unwrap()], "/structured_output");
    let (server, setup) = start(&llm).await;
    expect_no_writes(&server).await;
    // The model records 2 itself, like `rlp reject` in another terminal.
    let answered = entry(
        "2",
        Kind::Rejected,
        "The client has no timeout.",
        "No.",
        None,
    );
    fs::write(
        &script,
        format!(
            "echo '{}' >> '{}'\ncat '{}'\n",
            serde_json::to_string(&answered).unwrap(),
            setup.store().path(&PR.parse().unwrap()).display(),
            llm_fixture("claude-envelope.json"),
        ),
    )
    .unwrap();
    let out = setup.run(&["check", PR, "2", "6"]).await.unwrap();
    assert_eq!(out, "NEW 6 src/lib.rs:6\n");
    let entries = setup.store().load(&PR.parse().unwrap()).unwrap();
    assert_eq!(entries.last(), Some(&answered));
}

/// Nor does it get the reason of a rejection that another command corrects
/// meanwhile.
#[tokio::test]
async fn does_not_repeat_an_answer_corrected_meanwhile() {
    let scripts = tempfile::TempDir::new().unwrap();
    let script = scripts.path().join("model.sh");
    let llm = command_llm(&["sh", script.to_str().unwrap()], "/structured_output");
    let (server, setup) = start(&llm).await;
    expect_no_writes(&server).await;
    let pr = PR.parse().unwrap();
    // The model corrects 101 itself, like `rlp reject --amend` in another
    // terminal.
    let entries = setup.store().load(&pr).unwrap();
    let corrected = Entry {
        reason: Some("Another reason.".into()),
        ..entries.iter().find(|e| e.id == "101").unwrap().clone()
    };
    fs::write(
        &script,
        format!(
            "echo '{}' >> '{}'\ncat '{}'\n",
            serde_json::to_string(&corrected).unwrap(),
            setup.store().path(&pr).display(),
            llm_fixture("claude-envelope.json"),
        ),
    )
    .unwrap();
    let out = setup.run(&["check", PR, "2", "6"]).await.unwrap();
    assert_eq!(out, "NEW 6 src/lib.rs:6\n");
    let entries = setup.store().load(&pr).unwrap();
    assert!(entries.contains(&corrected));
    assert!(entries.iter().all(|e| e.id != "2"));
}

#[tokio::test]
async fn without_a_model_only_the_same_text_repeats() {
    let (server, setup) = start("").await;
    expect_no_writes(&server).await;
    let out = setup.run(&["check", PR, "--dry-run"]).await.unwrap();
    assert_eq!(
        out,
        "WOULD_REPEAT 1 src/lib.rs:1 same as 100: Deliberate.\n\
         NEW 2 src/lib.rs:2\n\
         NEW 6 src/lib.rs:6\n\
         NEW 10 src/lib.rs:10\n\
         WOULD_REPEAT 8 - same as 100: Deliberate.\n\
         NEW 11.1 src/c.rs:5\n\
         WOULD_REPEAT 20.1 src/a.rs:3 same as 100: Deliberate.\n\
         NEW 20.2 src/b.rs\n"
    );
}

#[tokio::test]
async fn a_failing_model_leaves_the_rest_new() {
    let (server, setup) = start(&command_llm(&["false"], "")).await;
    expect_no_writes(&server).await;
    let out = setup
        .run(&["check", PR, "--dry-run", "6", "2", "8", "20.2"])
        .await
        .unwrap();
    assert_eq!(
        out,
        "NEW 6 src/lib.rs:6\nNEW 2 src/lib.rs:2\nWOULD_REPEAT 8 - same as 100: Deliberate.\n\
         NEW 20.2 src/b.rs\n"
    );
}

#[tokio::test]
async fn checks_only_unrecorded_findings_that_exist() {
    let (server, setup) = start("").await;
    expect_no_writes(&server).await;
    let err = |r: anyhow::Result<String>| format!("{:#}", r.unwrap_err());
    assert_eq!(
        err(setup.run(&["check", PR, "6", "5"]).await),
        "finding 5 is already recorded as fixed"
    );
    assert_eq!(
        err(setup.run(&["check", PR, "99"]).await),
        "octo/repo#7 has no review thread that starts with comment 99 and no comment 99"
    );
    for id in ["20.3", "8.1", "21.1"] {
        let (comment, n) = id.split_once('.').unwrap();
        assert_eq!(
            err(setup.run(&["check", PR, id]).await),
            format!("octo/repo#7 has no comment or review {comment} with a finding {n}")
        );
    }
    let config = setup.dir.path().join("config.toml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{text}llm.template = \"command\"\n")).unwrap();
    assert_eq!(
        err(setup.run(&["check", PR]).await),
        "llm.template is \"command\", but llm.command is empty"
    );
}

fn request() -> MatchRequest {
    MatchRequest {
        candidates: vec![Candidate {
            id: "101".into(),
            path: None,
            line: None,
            finding: "Missing timeout.".into(),
            reason: "Has one.".into(),
        }],
        findings: ["2", "6"]
            .map(|id| FindingText {
                id: id.into(),
                path: None,
                line: None,
                finding: "No timeout.".into(),
            })
            .into(),
    }
}

async fn ask(argv: &[&str], pointer: &str, timeout: Duration) -> anyhow::Result<MatchResponse> {
    let argv = argv.iter().map(|&a| a.to_owned()).collect();
    CommandBackend::new(argv, vec![pointer.to_owned()], timeout)
        .match_findings(&request())
        .await
}

#[tokio::test]
async fn runs_the_model_command() {
    let long = Duration::from_secs(30);
    let plain = ask(&["cat", &llm_fixture("plain.json")], "", long)
        .await
        .unwrap();
    assert_eq!(plain.results.len(), 2);
    assert_eq!(plain.results[0].candidate.as_deref(), Some("101"));

    // The schema is put into the arguments. A relative path to the command is
    // relative to where rlp runs, not to the empty directory it runs in.
    let cwd = std::env::current_dir().unwrap();
    let tmp = tempfile::Builder::new()
        .prefix(".rlp-test-")
        .tempdir_in(&cwd)
        .unwrap();
    let tmp = tmp.path();
    let schema_file = tmp.join("schema.json");
    ask(
        &[
            "sh",
            "-c",
            "printf %s \"$1\" > \"$2\"; cat \"$3\"",
            "sh",
            "{schema}",
            schema_file.to_str().unwrap(),
            &llm_fixture("plain.json"),
        ],
        "",
        long,
    )
    .await
    .unwrap();
    assert_eq!(
        fs::read_to_string(&schema_file).unwrap(),
        review_loop::matcher::SCHEMA
    );
    // The prompt arrives on stdin.
    let script = tmp.join("model.sh");
    fs::write(&script, "#!/bin/sh\ncat > \"$1\"\ncat \"$2\"\n").unwrap();
    fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let relative = script
        .strip_prefix(&cwd)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let prompt = tmp.join("prompt.txt");
    let answer = ask(
        &[
            &relative,
            prompt.to_str().unwrap(),
            &llm_fixture("plain.json"),
        ],
        "",
        long,
    )
    .await
    .unwrap();
    assert_eq!(answer, plain);
    let prompt = fs::read_to_string(prompt).unwrap();
    assert!(prompt.starts_with("You compare findings"));
    assert!(prompt.contains("\"reason\": \"Has one.\""));

    let err = |r: anyhow::Result<MatchResponse>| format!("{:#}", r.unwrap_err());
    assert_eq!(
        err(ask(&[], "", long).await),
        "the language model command is empty"
    );
    assert_eq!(
        err(ask(&["false"], "", long).await),
        "false failed (exit status: 1): "
    );
    assert_eq!(
        err(ask(&["echo", "no"], "", long).await),
        "can't read the answer of echo: it is not JSON: expected ident at line 1 column 2"
    );
    assert!(
        err(ask(&["/no/such/program"], "", long).await).starts_with("can't run /no/such/program: ")
    );
    assert_eq!(
        err(ask(&["sleep", "10"], "", Duration::from_millis(100)).await),
        "sleep took longer than 0s"
    );
}

#[tokio::test]
async fn answers_findings_a_rule_covers() {
    let answer = json!({ "results": [
        { "finding": "2", "candidate": "101", "certain": true, "why": "Same." },
        { "finding": "11.1", "candidate": "rule:coded", "certain": true, "why": "Not codex." },
        { "finding": "20.2", "candidate": "rule:new", "certain": true, "why": "New things." },
    ] });
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("answer.json");
    fs::write(&file, answer.to_string()).unwrap();
    let (server, setup) = start(&command_llm(&["cat", file.to_str().unwrap()], "")).await;
    fs::write(
        setup.dir.path().join("rules.toml"),
        r#"
        [[rule]]
        id = "new"
        description = "New things."
        reply = "Later."
        path = "src/*.rs"

        [[rule]]
        id = "coded"
        description = "Anything."
        reply = "No."
        bot = "codex"

        [[rule]]
        id = "exact"
        description = "Something new."
        reply = "Not now."
        bot = "codex"
        example = "Something new."
        "#,
    )
    .unwrap();
    let out = setup.run(&["check", PR, "--dry-run"]).await.unwrap();
    assert_eq!(
        out,
        "WOULD_REPEAT 1 src/lib.rs:1 same as 100: Deliberate.\n\
         WOULD_REPEAT 2 src/lib.rs:2 same as 101: Has one.\n\
         WOULD_RULE 6 src/lib.rs:6 rule exact: Not now.\n\
         NEW 10 src/lib.rs:10\n\
         WOULD_REPEAT 8 - same as 100: Deliberate.\n\
         NEW 11.1 src/c.rs:5\n\
         WOULD_REPEAT 20.1 src/a.rs:3 same as 100: Deliberate.\n\
         WOULD_RULE 20.2 src/b.rs rule new: Later.\n"
    );
    let out = setup
        .run(&["--json", "check", PR, "--dry-run", "20.2"])
        .await
        .unwrap();
    let line: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (&line["verdict"], &line["rule"], &line["why"]),
        (&json!("would_rule"), &json!("new"), &json!("New things."))
    );

    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/pulls/7/comments/6/replies"))
        .and(body_partial_json(json!({ "body": "Not now." })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_partial_json(json!({ "variables": { "id": "T6" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": { "resolveReviewThread": { "thread": { "id": "T6" } } } }),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let out = setup.run(&["check", PR, "6"]).await.unwrap();
    assert_eq!(out, "RULE 6 src/lib.rs:6 rule exact: Not now.\n");
    let entry = setup
        .store()
        .load(&PR.parse().unwrap())
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (
            entry.id.as_str(),
            entry.rule.as_deref(),
            entry.reason.as_deref()
        ),
        ("6", Some("exact"), Some("Not now."))
    );
}
