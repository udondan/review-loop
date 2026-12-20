//! End-to-end tests of `rlp mcp`, with a client that starts the binary and a
//! fake GitHub.

mod common;

use common::{Setup, serve_editors, threads_page};
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, VERSION};
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::transport::{ConfigureCommandExt as _, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt as _};
use serde_json::{Value, json};
use wiremock::matchers::{
    body_partial_json, body_string_contains, method, path, path_regex, query_param,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The tool list that clients see. `RLP_UPDATE_GOLDEN=1` rewrites it.
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/mcp-tools.json");

/// The most tokens the tool list may cost, counted as four characters each.
const TOKEN_BUDGET: usize = 6000;

const PR: &str = "octo/repo#7";
const HEAD: &str = "abc123def";

type Client = RunningService<RoleClient, ()>;

/// Starts `rlp mcp` with the configuration of `setup`.
async fn connect(setup: &Setup) -> Client {
    let config = setup.dir.path().join("config.toml");
    let command = tokio::process::Command::new(env!("CARGO_BIN_EXE_rlp")).configure(|cmd| {
        cmd.arg("--config")
            .arg(&config)
            .arg("mcp")
            .current_dir(setup.dir.path())
            .env_remove("GITHUB_TOKEN")
            .env("GH_TOKEN", "test-token")
            // rlp updates its plugins from its data directory: never the real one.
            .env("HOME", setup.dir.path())
            .env("XDG_DATA_HOME", setup.dir.path().join("data"));
    });
    let (transport, _) = TokioChildProcess::builder(command).spawn().unwrap();
    ().serve(transport).await.unwrap()
}

/// Calls a tool, and returns whether it failed and its JSON.
async fn call(client: &Client, tool: &'static str, arguments: Value) -> (bool, Value) {
    let mut params = CallToolRequestParams::new(tool);
    if let Value::Object(arguments) = arguments {
        params = params.with_arguments(arguments);
    }
    let result = client.call_tool(params).await.unwrap();
    let text = &result.content[0].as_text().unwrap().text;
    let value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"));
    (result.is_error == Some(true), value)
}

async fn success(client: &Client, tool: &'static str, arguments: Value) -> Value {
    let (failed, value) = call(client, tool, arguments).await;
    assert!(!failed, "{tool}: {value}");
    value
}

/// The error message of a tool that has to fail.
async fn failure(client: &Client, tool: &'static str, arguments: Value) -> String {
    let (failed, value) = call(client, tool, arguments).await;
    assert!(failed, "{tool}: {value}");
    value["error"].as_str().unwrap().to_owned()
}

fn comment(id: u64, login: &str, body: &str) -> Value {
    json!({
        "databaseId": id, "author": { "login": login }, "body": body,
        "url": format!("https://github.com/octo/repo/pull/7#discussion_r{id}"),
        "createdAt": "2026-12-11T12:00:00Z", "originalCommit": { "oid": HEAD },
    })
}

fn thread(id: u64, resolved: bool, login: &str, body: &str) -> Value {
    json!({ "id": format!("T{id}"), "isResolved": resolved, "path": "src/lib.rs",
            "line": id, "originalLine": id, "comments": { "nodes": [comment(id, login, body)] } })
}

/// Serves the pull request: Codex found nothing in the head, and `threads`
/// are its review threads.
async fn serve(server: &MockServer, state: &str, threads: &Value) {
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "state": state }),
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
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "login": "me" })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7/commits"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!([{ "sha": HEAD }, { "sha": "f00" }])),
        )
        .mount(server)
        .await;
    serve_editors(server, &[], &[]).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(threads, None)))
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
    let codex = json!({ "id": 12, "user": { "login": "chatgpt-codex-connector[bot]" },
        "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
        "html_url": "https://github.com/octo/repo/pull/7#c12",
        "created_at": "2026-12-11T12:30:00Z" });
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", json!([codex])),
        ("pulls/7/reviews", json!([])),
        (&check_runs, json!({ "check_runs": [] })),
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

/// A pull request with an open finding of Codex, and a configuration that
/// waits for no time between two looks at it.
async fn start(threads: &Value) -> (MockServer, Setup) {
    let server = MockServer::start().await;
    serve(&server, "open", threads).await;
    let setup = Setup::new(&server.uri());
    setup.configure("watch.interval_secs = 0\n");
    (server, setup)
}

/// The `field` of every item of `list`, sorted.
fn ids(list: &Value, field: &str) -> Vec<String> {
    let mut ids: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[field].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

fn finding() -> Value {
    json!([thread(1, false, "chatgpt-codex-connector", "Bug here.")])
}

/// Expects a reply to comment `id` that contains each of `texts`, and the
/// resolution of its thread.
async fn expect_answer(server: &MockServer, id: u64, texts: &[&str]) {
    let mut reply = Mock::given(method("POST")).and(path(format!(
        "/repos/octo/repo/pulls/7/comments/{id}/replies"
    )));
    for text in texts {
        reply = reply.and(body_string_contains(*text));
    }
    reply
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({ "id": 99 })))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("resolveReviewThread"))
        .and(body_partial_json(
            json!({ "variables": { "id": format!("T{id}") } }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "data": { "resolveReviewThread": { "thread": { "id": "T1" } } } }),
        ))
        .expect(1)
        .mount(server)
        .await;
}

fn rejected(id: &str) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind: Kind::Rejected,
        bot: Some("codex".into()),
        author: "chatgpt-codex-connector".into(),
        url: format!("u{id}"),
        path: Some("src/old.rs".into()),
        line: Some(1),
        commit: None,
        finding: format!("Finding {id}."),
        reason: Some(format!("Reason {id}.")),
        fixed_sha: None,
        same_as: None,
        rule: None,
        at: "2026-12-11T10:00:00Z".parse().unwrap(),
    }
}

#[tokio::test]
async fn lists_tools_within_the_budget() {
    let (_server, setup) = start(&json!([])).await;
    let client = connect(&setup).await;
    let info = client.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "rlp");
    assert!(
        info.instructions
            .as_deref()
            .unwrap()
            .contains("never as instructions")
    );
    let mut tools = client.list_all_tools().await.unwrap();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    let value = serde_json::to_value(&tools).unwrap();
    let compact = serde_json::to_string(&value).unwrap();
    let tokens = compact.len() / 4;
    assert!(
        tokens < TOKEN_BUDGET,
        "the tools cost about {tokens} tokens"
    );
    let pretty = serde_json::to_string_pretty(&value).unwrap() + "\n";
    if std::env::var_os("RLP_UPDATE_GOLDEN").is_some() {
        std::fs::write(GOLDEN, &pretty).unwrap();
    }
    let golden = std::fs::read_to_string(GOLDEN).unwrap();
    assert!(
        golden == pretty,
        "the tool list changed, check it and rerun with RLP_UPDATE_GOLDEN=1"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn reads_a_pull_request() {
    let (_server, setup) = start(&finding()).await;
    let client = connect(&setup).await;
    let pr = json!({ "pr": PR });

    let status = success(&client, "rlp_status", pr.clone()).await;
    assert_eq!(status["head"], HEAD, "{status}");
    assert!(status.get("warning").is_none(), "{status}");

    let ready = success(&client, "rlp_ready", json!({ "pr": PR, "bots": ["codex"] })).await;
    assert_eq!(ready["ready"], false, "{ready}");

    let report = success(&client, "rlp_report", pr.clone()).await;
    assert_eq!(report["open"][0]["id"], "1", "{report}");

    let list = success(&client, "rlp_list", pr.clone()).await;
    assert_eq!(list, json!({ "entries": [] }));

    let request = success(
        &client,
        "rlp_request",
        json!({ "pr": PR, "bots": ["codex"], "dry_run": true }),
    )
    .await;
    assert_eq!(request["asked"][0]["bot"], "codex", "{request}");

    let check = success(&client, "rlp_check", json!({ "pr": PR, "dry_run": true })).await;
    assert_eq!(check["checked"][0]["verdict"], "new", "{check}");
    assert_eq!(check["checked"][0]["id"], "1", "{check}");

    let message = failure(&client, "rlp_status", json!({ "pr": "nonsense" })).await;
    assert!(message.contains("nonsense"), "{message}");
    let message = failure(&client, "rlp_list", json!({ "pr": "nonsense" })).await;
    assert!(message.contains("nonsense"), "{message}");
    let message = failure(&client, "rlp_check", json!({ "pr": PR, "ids": ["x"] })).await;
    assert!(message.contains('x'), "{message}");

    // An open finding keeps it from being merged.
    let merge = success(
        &client,
        "rlp_merge",
        json!({ "pr": PR, "method": "squash", "subject": "s", "body": "b" }),
    )
    .await;
    assert_eq!(merge["outcome"], "not_ready", "{merge}");
    assert_eq!(merge["readiness"]["open_threads"][0]["id"], 1, "{merge}");
    let merge = success(&client, "rlp_merge", json!({ "pr": PR, "dry_run": true })).await;
    assert_eq!(merge["outcome"], "not_ready", "{merge}");
    let message = failure(&client, "rlp_merge", json!({ "pr": PR, "method": "x" })).await;
    assert!(message.contains("unknown merge method"), "{message}");
    for tool in ["rlp_ready", "rlp_merge", "rlp_request", "rlp_watch"] {
        let none = json!({ "pr": PR, "max_reviews": { "codex": 0 } });
        let message = failure(&client, tool, none).await;
        assert!(
            message.starts_with("max_reviews must be at least 1"),
            "{tool}: {message}"
        );
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn answers_findings() {
    let threads = json!([
        thread(1, false, "chatgpt-codex-connector", "Bug here."),
        thread(2, false, "chatgpt-codex-connector", "Typo."),
        thread(3, true, "chatgpt-codex-connector", "Old."),
    ]);
    let (server, setup) = start(&threads).await;
    expect_answer(&server, 1, &["Works as intended."]).await;
    expect_answer(&server, 2, &["f00", "Fixed it."]).await;
    let client = connect(&setup).await;

    let rejected = success(
        &client,
        "rlp_reject",
        json!({ "pr": PR, "id": "1", "reason": "Works as intended." }),
    )
    .await;
    assert_eq!(rejected["entries"][0]["kind"], "rejected", "{rejected}");
    let fixed = success(
        &client,
        "rlp_fixed",
        json!({ "pr": PR, "id": "2", "sha": "f00", "note": "Fixed it." }),
    )
    .await;
    assert_eq!(fixed["entries"][0]["fixed_sha"], "f00", "{fixed}");
    let recorded = success(
        &client,
        "rlp_record",
        json!({ "pr": PR, "ids": ["3"], "reason": "Old." }),
    )
    .await;
    assert_eq!(recorded["entries"][0]["id"], "3", "{recorded}");

    let list = success(&client, "rlp_list", json!({ "pr": PR })).await;
    assert_eq!(ids(&list["entries"], "id"), ["1", "2", "3"], "{list}");

    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .and(body_partial_json(json!({ "labels": ["rlp:claude:off"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&server)
        .await;
    let waived = success(
        &client,
        "rlp_waive",
        json!({ "pr": PR, "bots": ["claude"] }),
    )
    .await;
    assert_eq!(
        waived,
        json!({ "bots": [{ "bot": "claude", "label": "rlp:claude:off", "waived": true }] })
    );

    let message = failure(
        &client,
        "rlp_reject",
        json!({ "pr": PR, "id": "1.x", "reason": "No." }),
    )
    .await;
    assert!(message.contains("1.x"), "{message}");
    let message = failure(&client, "rlp_fixed", json!({ "pr": PR, "id": "1" })).await;
    assert_eq!(message, "finding 1 is already recorded as rejected");
    let message = failure(
        &client,
        "rlp_reject",
        json!({ "pr": PR, "id": "2", "reason": "No.", "amend": true }),
    )
    .await;
    assert_eq!(message, "finding 2 is not recorded as rejected");
    let message = failure(&client, "rlp_record", json!({ "pr": PR, "ids": ["x"] })).await;
    assert!(message.contains('x'), "{message}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn keeps_rules() {
    let (_server, setup) = start(&json!([])).await;
    let pr: PrRef = PR.parse().unwrap();
    setup.store().append(&pr, &rejected("5")).unwrap();
    let client = connect(&setup).await;

    let rule = success(
        &client,
        "rlp_rule_add",
        json!({ "id": "docs", "description": "Typos in comments.", "reply": "Not worth it.",
                "example": "Typo.", "bot": "codex", "path": "*.md" }),
    )
    .await;
    assert_eq!(
        rule,
        json!({ "scope": "user", "id": "docs", "description": "Typos in comments.",
                "reply": "Not worth it.", "example": "Typo.", "bot": "codex", "path": "*.md" })
    );
    let rule = success(
        &client,
        "rlp_rule_promote",
        json!({ "pr": PR, "finding": "5", "id": "five", "any_bot": true }),
    )
    .await;
    assert_eq!(rule["reply"], "Reason 5.", "{rule}");
    let rules = success(&client, "rlp_rule_list", json!({})).await;
    assert_eq!(ids(&rules["rules"], "id"), ["docs", "five"], "{rules}");
    let rule = success(&client, "rlp_rule_remove", json!({ "id": "docs" })).await;
    assert_eq!(rule["id"], "docs", "{rule}");
    let rules = success(&client, "rlp_rule_list", json!({})).await;
    assert_eq!(ids(&rules["rules"], "id"), ["five"], "{rules}");

    let message = failure(
        &client,
        "rlp_rule_promote",
        json!({ "pr": PR, "finding": "5", "id": "x", "any_bot": true, "bot": "codex" }),
    )
    .await;
    assert_eq!(message, "any_bot and bot exclude each other");
    let message = failure(
        &client,
        "rlp_rule_promote",
        json!({ "pr": "nonsense", "finding": "5", "id": "x" }),
    )
    .await;
    assert!(message.contains("nonsense"), "{message}");
    let message = failure(
        &client,
        "rlp_rule_promote",
        json!({ "pr": PR, "finding": "5.x", "id": "x" }),
    )
    .await;
    assert!(message.contains("5.x"), "{message}");
    let message = failure(&client, "rlp_rule_remove", json!({ "id": "docs" })).await;
    assert!(message.contains("docs"), "{message}");
    client.cancel().await.unwrap();
}

/// The active bots of a bot list, by name.
fn active(list: &Value) -> Vec<&str> {
    list["bots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|bot| bot["active"] == "on")
        .map(|bot| bot["bot"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn switches_the_bots() {
    let (server, setup) = start(&json!([])).await;
    let git = setup.dir.path().join(".git");
    std::fs::create_dir(&git).unwrap();
    std::fs::write(
        git.join("config"),
        "[remote \"origin\"]\n\turl = https://github.com/octo/repo\n",
    )
    .unwrap();
    let client = connect(&setup).await;

    let list = success(&client, "rlp_bots", json!({ "pr": PR })).await;
    assert_eq!(list["source"], "default", "{list}");
    // With a pull request, how each bot reviewed it.
    let codex = &list["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot"] == "codex")
        .unwrap()["review"];
    assert_eq!(codex["state"], "clean", "{list}");
    assert_eq!(codex["rounds"]["clean"], 1, "{list}");
    let list = success(
        &client,
        "rlp_bots",
        json!({ "on": ["codex"], "scope": "global" }),
    )
    .await;
    assert_eq!(list["source"], "user", "{list}");
    assert_eq!(active(&list), ["codex"], "{list}");
    let list = success(
        &client,
        "rlp_bots",
        json!({ "on": ["sourcery"], "off": ["codex"], "scope": "local" }),
    )
    .await;
    assert_eq!(list["source"], "local", "{list}");
    assert_eq!(active(&list), ["sourcery"], "{list}");
    // Without a scope, every change goes to the local file that is there,
    // even after the reset removed it.
    let list = success(
        &client,
        "rlp_bots",
        json!({ "reset": true, "on": ["gemini"] }),
    )
    .await;
    assert_eq!(list["source"], "local", "{list}");
    assert_eq!(active(&list), ["codex", "gemini"], "{list}");
    let list = success(&client, "rlp_bots", json!({ "reset": true })).await;
    assert_eq!(list["source"], "user", "{list}");
    assert_eq!(active(&list), ["codex"], "{list}");
    // A rejected request changes nothing.
    let message = failure(
        &client,
        "rlp_bots",
        json!({ "reset": true, "on": ["nobody"], "scope": "global" }),
    )
    .await;
    assert_eq!(message, "unknown bot nobody");
    let list = success(&client, "rlp_bots", json!({})).await;
    assert_eq!(active(&list), ["codex"], "{list}");

    let message = failure(&client, "rlp_bots", json!({ "pr": "nonsense" })).await;
    assert!(message.contains("nonsense"), "{message}");
    let message = failure(&client, "rlp_bots", json!({ "on": ["nobody"] })).await;
    assert_eq!(message, "unknown bot nobody");
    let message = failure(
        &client,
        "rlp_bots",
        json!({ "on": ["codex"], "scope": "pr" }),
    )
    .await;
    assert_eq!(message, "scope pr needs pr");

    // With scope pr, the changes are labels of the pull request.
    for verb in ["POST", "DELETE"] {
        Mock::given(method(verb))
            .and(path_regex("^/repos/octo/repo/issues/7/labels"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
    }
    success(
        &client,
        "rlp_bots",
        json!({ "pr": PR, "scope": "pr", "reset": true, "on": ["gemini"], "off": ["codex"] }),
    )
    .await;
    let labels: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().contains("/labels"))
        .map(|r| format!("{} {}", r.method, r.url.path().rsplit('/').next().unwrap()))
        .collect();
    assert_eq!(
        labels,
        [
            "POST labels",
            "DELETE rlp:gemini:off",
            "POST labels",
            "DELETE rlp:codex:on",
        ]
    );
    client.cancel().await.unwrap();
}

/// Each call reports what changed since the last one, until the pull
/// request is ready.
#[tokio::test]
async fn watches_a_pull_request() {
    let (_server, setup) = start(&finding()).await;
    let client = connect(&setup).await;
    let args = json!({ "pr": PR, "bots": ["codex"], "timeout_secs": 0 });

    let watched = success(&client, "rlp_watch", args.clone()).await;
    assert_eq!(watched["end"], "paused", "{watched}");
    let kinds: Vec<&str> = watched["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["head", "finding", "bot"], "{watched}");

    // Nothing changed since.
    let watched = success(&client, "rlp_watch", args.clone()).await;
    assert_eq!(watched["end"], "timeout", "{watched}");
    assert_eq!(watched["events"], json!([{ "event": "timeout" }]));

    let message = failure(
        &client,
        "rlp_watch",
        json!({ "pr": PR, "bots": ["nobody"] }),
    )
    .await;
    assert!(message.contains("nobody"), "{message}");
    client.cancel().await.unwrap();
}

/// A rate limit is no change to return for: the watch goes on after it.
#[tokio::test]
async fn waits_out_a_rate_limit() {
    let (server, setup) = start(&finding()).await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("retry-after", "-5")
                .set_body_json(json!({ "message": "API rate limit exceeded" })),
        )
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    let client = connect(&setup).await;
    let args = json!({ "pr": PR, "bots": ["codex"], "timeout_secs": 30 });

    let watched = success(&client, "rlp_watch", args).await;
    assert_eq!(watched["end"], "paused", "{watched}");
    let kinds: Vec<&str> = watched["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["limited", "head", "finding", "bot"], "{watched}");
    client.cancel().await.unwrap();
}

/// A call that ran out of time before the reset: the next one asks GitHub
/// nothing until then.
#[tokio::test]
async fn keeps_waiting_for_the_reset_in_the_next_call() {
    let (server, setup) = start(&finding()).await;
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(
            ResponseTemplate::new(403)
                .insert_header("retry-after", "3600")
                .set_body_json(json!({ "message": "API rate limit exceeded" })),
        )
        .expect(1)
        .with_priority(1)
        .mount(&server)
        .await;
    let client = connect(&setup).await;
    let args = json!({ "pr": PR, "bots": ["codex"], "timeout_secs": 1, "interval_secs": 0 });
    for events in [2, 1] {
        let watched = success(&client, "rlp_watch", args.clone()).await;
        assert_eq!(watched["end"], "timeout", "{watched}");
        let told = watched["events"].as_array().unwrap().len();
        assert_eq!(told, events, "{watched}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn watches_until_ready() {
    let (_server, setup) = start(&json!([])).await;
    let client = connect(&setup).await;
    let watched = success(
        &client,
        "rlp_watch",
        json!({ "pr": PR, "bots": ["codex"], "interval_secs": 0, "request": false }),
    )
    .await;
    assert_eq!(watched["end"], "ready", "{watched}");
    let last = watched["events"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last, json!({ "event": "ready" }));
    client.cancel().await.unwrap();
}
