//! Results for an earlier commit that changes the same as the head, as after
//! a rebase, against a fake GitHub.

mod common;

use common::{Setup, serve_editors, threads_page};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "eeee0000head";
/// The head before the rebase.
const OLD: &str = "dddd0000old";
/// An earlier head that changes something else.
const OTHER: &str = "cccc0000other";
/// The commit of the base the pull request was last compared with.
const BASE: &str = "0123456789abcdef0123456789abcdef01234567";

/// A patch of `src/lib.rs` whose hunk starts at `line`.
fn patch(line: u32, added: &str) -> String {
    format!("@@ -{line},2 +{line},3 @@ fn main() {{\n a\n+{added}\n b")
}

/// A comparison with its merge base, with the patch of `src/lib.rs` and an
/// image without a patch.
fn compared(patch: &str) -> Value {
    json!({ "files": [
        { "filename": "src/lib.rs", "status": "modified", "sha": "b1", "patch": patch },
        { "filename": "logo.png", "status": "added", "sha": "b2" },
    ] })
}

/// A clean result of Claude, as a check of `sha`.
fn claude_check() -> Value {
    json!({ "check_runs": [{
        "id": 5, "name": "Claude Code Review", "status": "completed", "conclusion": "success",
        "html_url": "https://github.com/octo/repo/runs/5",
        "completed_at": "2026-12-11T11:00:00Z", "app": { "slug": "claude" },
        "output": { "title": "Code review found no issues", "summary": "" },
    }] })
}

/// How the fake GitHub answers.
struct Pull {
    /// The comparison of the head with its merge base; `None` for a 404.
    head: Option<Value>,
    /// The comparison of `OLD`.
    old: Value,
    /// How GitHub answers for the checks of `OLD`.
    old_checks: ResponseTemplate,
    /// How often each comparison is expected.
    compares: u64,
    /// What the head is compared with: `BASE`, or the branch when GitHub
    /// names no commit of it.
    base: &'static str,
}

impl Default for Pull {
    fn default() -> Self {
        Self {
            head: Some(compared(&patch(10, "x"))),
            // The rebase shifted the lines.
            old: compared(&patch(4, "x")),
            old_checks: ResponseTemplate::new(200).set_body_json(claude_check()),
            compares: 1,
            base: BASE,
        }
    }
}

fn get(server_path: &str) -> wiremock::MockBuilder {
    Mock::given(method("GET")).and(path(format!("/repos/octo/repo/{server_path}")))
}

async fn serve(pull: Pull) -> MockServer {
    let server = MockServer::start().await;
    let base = if pull.base == BASE { BASE } else { "" };
    let state = json!({ "head": { "sha": HEAD }, "base": { "ref": "main", "sha": base } });
    get("pulls/7")
        .respond_with(ResponseTemplate::new(200).set_body_json(state))
        .mount(&server)
        .await;
    get(&format!("commits/{HEAD}"))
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
    // Two pages of force pushes; one replaced a commit that is gone.
    for (after, nodes, next) in [
        (
            None,
            json!([{ "beforeCommit": { "oid": OTHER } }, { "beforeCommit": null }]),
            Some("c1"),
        ),
        (
            Some("c1"),
            // Pushed twice, as head again after another commit.
            json!([{ "beforeCommit": { "oid": OLD } }, { "beforeCommit": { "oid": OLD } }]),
            None,
        ),
    ] {
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("HEAD_REF_FORCE_PUSHED_EVENT"))
            .and(wiremock::matchers::body_partial_json(
                json!({ "variables": { "after": after } }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
                "repository": { "pullRequest": { "timelineItems": {
                    "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next },
                    "nodes": nodes,
                } } }
            } })))
            .mount(&server)
            .await;
    }
    // Codex reviewed the head before the rebase, by the start of its SHA.
    let comments = json!([{
        "id": 1, "user": { "login": "chatgpt-codex-connector[bot]" },
        "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `dddd000`",
        "html_url": "https://github.com/octo/repo/pull/7#c1",
        "created_at": "2026-12-11T11:00:00Z",
    }]);
    let head_checks = format!("commits/{HEAD}/check-runs");
    let empty = json!({ "check_runs": [], "statuses": [] });
    for (name, body) in [
        ("issues/7/comments", comments),
        ("pulls/7/reviews", json!([])),
        (&head_checks, empty.clone()),
        (&format!("commits/{HEAD}/status"), empty.clone()),
        (&format!("commits/{OLD}/status"), empty.clone()),
    ] {
        get(name)
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    get(&format!("commits/{OLD}/check-runs"))
        .and(query_param("page", "1"))
        .respond_with(pull.old_checks)
        .mount(&server)
        .await;
    let head = match pull.head {
        Some(body) => ResponseTemplate::new(200).set_body_json(body),
        None => ResponseTemplate::new(404).set_body_json(json!({ "message": "Not Found" })),
    };
    let other = compared(&patch(4, "y"));
    for (commit, answer) in [
        (HEAD, head),
        (
            OLD,
            ResponseTemplate::new(200).set_body_json(pull.old.clone()),
        ),
        (
            "dddd000",
            ResponseTemplate::new(200).set_body_json(pull.old),
        ),
        (OTHER, ResponseTemplate::new(200).set_body_json(other)),
    ] {
        get(&format!("compare/{}...{commit}", pull.base))
            .respond_with(answer)
            .expect(..=pull.compares)
            .mount(&server)
            .await;
    }
    server
}

/// Codex and Claude reviewed the head before the rebase; both count.
#[tokio::test]
async fn counts_results_of_a_rebased_head() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["--json", "ready", "octo/repo#7"])
        .await
        .unwrap();
    let readiness: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(readiness["ready"], true, "{text}");
    let bots = readiness["bots"].as_array().unwrap();
    let commit = |bot: &str| {
        bots.iter()
            .find(|b| b["bot"] == bot)
            .map(|b| b["commit"].clone())
    };
    assert_eq!(commit("claude"), Some(json!(OLD)));
    // The checks of a head that was pushed twice count once.
    let claude = bots.iter().find(|b| b["bot"] == "claude").unwrap();
    assert_eq!(claude["passes"], 1, "{text}");
    assert_eq!(commit("codex"), Some(json!("dddd000")));
}

/// `watch` compares each commit once, and `request` asks no bot whose result
/// still counts.
#[tokio::test]
async fn watch_compares_each_commit_once() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["watch", "octo/repo#7", "--request", "--dry-run"])
        .await
        .unwrap();
    assert!(!text.contains("REQUEST"), "{text}");
    assert!(text.ends_with("READY\n"), "{text}");
}

/// After a conflict was resolved, the changes differ: the bots review again.
#[tokio::test]
async fn other_changes_need_new_results() {
    let server = serve(Pull {
        old: compared(&patch(4, "resolved")),
        // Once for `status`, once for `request`.
        compares: 2,
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["--json", "status", "octo/repo#7"])
        .await
        .unwrap();
    let status: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        status["bots"],
        json!([{ "bot": "codex", "state": "waiting", "url": null, "passes": 0 }])
    );
    let text = setup
        .run(&["request", "octo/repo#7", "--bot", "codex", "--dry-run"])
        .await
        .unwrap();
    assert!(text.starts_with("WOULD_REQUEST codex"), "{text}");
}

/// Without the changes of the head, nothing else counts.
#[tokio::test]
async fn needs_the_changes_of_the_head() {
    for head in [
        None,
        Some(
            json!({ "files": vec![json!({ "filename": "a", "status": "added", "sha": "b" }); 300] }),
        ),
    ] {
        let server = serve(Pull {
            head,
            ..Pull::default()
        })
        .await;
        let setup = Setup::new(&server.uri());
        let text = setup
            .run(&["--json", "status", "octo/repo#7"])
            .await
            .unwrap();
        let status: Value = serde_json::from_str(&text).unwrap();
        // Claude's check on the earlier head doesn't count: only Codex is listed.
        let bots = status["bots"].as_array().unwrap();
        assert_eq!(bots.len(), 1, "{text}");
        assert_eq!(bots[0]["bot"], "codex", "{text}");
        assert_eq!(bots[0]["state"], "waiting", "{text}");
    }
}

/// A bot can opt out; with every bot out, no commit is compared.
#[tokio::test]
async fn bots_can_opt_out() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("bots.codex.ready.same_changes = false\n");
    let text = setup
        .run(&["--json", "status", "octo/repo#7"])
        .await
        .unwrap();
    let status: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status["bots"][0]["bot"], "claude", "{text}");
    assert_eq!(status["bots"][1]["state"], "waiting", "{text}");

    // The checks of an earlier head don't make a bot that opted out take
    // part.
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("bots.claude.ready.same_changes = false\n");
    let text = setup
        .run(&["--json", "status", "octo/repo#7"])
        .await
        .unwrap();
    let status: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status["bots"].as_array().unwrap().len(), 1, "{text}");
    assert_eq!(status["bots"][0]["bot"], "codex", "{text}");

    let server = serve(Pull {
        compares: 0,
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    for (name, _) in review_loop::bots::DEFAULTS {
        setup.configure(&format!("bots.{name}.ready.same_changes = false\n"));
    }
    let text = setup
        .run(&["--json", "status", "octo/repo#7"])
        .await
        .unwrap();
    let status: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status["bots"][0]["state"], "waiting", "{text}");
}

/// Checks of an earlier head that the token may not read are left out;
/// other errors are not.
#[tokio::test]
async fn reads_the_checks_of_earlier_heads() {
    let forbidden =
        ResponseTemplate::new(403).set_body_json(json!({ "message": "Resource not accessible" }));
    let server = serve(Pull {
        old_checks: forbidden,
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&["--json", "status", "octo/repo#7"])
        .await
        .unwrap();
    let status: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status["bots"][0]["bot"], "codex", "{text}");

    let server = serve(Pull {
        old_checks: ResponseTemplate::new(500),
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let err = setup.run(&["status", "octo/repo#7"]).await.unwrap_err();
    assert!(
        format!("{err:#}").contains("checks of dddd0000old"),
        "{err:#}"
    );
}

/// An answer that GitHub should not give is an error.
#[tokio::test]
async fn fails_on_unexpected_answers() {
    let server = serve(Pull::default()).await;
    get(&format!("compare/{BASE}...{HEAD}"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .with_priority(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let err = setup.run(&["status", "octo/repo#7"]).await.unwrap_err();
    assert!(
        format!("{err:#}").contains(&format!("to compare eeee0000head with {BASE}")),
        "{err:#}"
    );

    let server = serve(Pull::default()).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("HEAD_REF_FORCE_PUSHED_EVENT"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "data": { "repository": null } })),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let err = setup.run(&["status", "octo/repo#7"]).await.unwrap_err();
    assert!(
        format!("{err:#}").contains("octo/repo#7 not found"),
        "{err:#}"
    );
}

/// `--max-age` takes the earlier commits that change the same from the
/// store too.
#[tokio::test]
async fn takes_earlier_commits_from_the_store() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "600"];
    let live = setup.run(&args).await.unwrap();
    server.reset().await;
    assert_eq!(setup.run(&args).await.unwrap(), live);
}

/// What a commit changes doesn't age: with any `--max-age`, a later command
/// compares no commit again, while it reads the rest anew.
#[tokio::test]
async fn compares_a_commit_once_for_good() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "0"];
    let first = setup.run(&args).await.unwrap();
    // The comparisons may each be asked once: the server checks on drop.
    assert_eq!(setup.run(&args).await.unwrap(), first);
}

/// Compared with a branch, which moves on, what a commit changes ages like
/// any other part.
#[tokio::test]
async fn compares_with_a_branch_anew() {
    let server = serve(Pull {
        compares: 2,
        base: "main",
        ..Pull::default()
    })
    .await;
    let setup = Setup::new(&server.uri());
    let args = ["--json", "ready", "octo/repo#7", "--max-age", "0"];
    let first = setup.run(&args).await.unwrap();
    assert_eq!(setup.run(&args).await.unwrap(), first);
    let asked = server.received_requests().await.unwrap();
    let compares = asked
        .iter()
        .filter(|r| r.url.path().ends_with(&format!("main...{OLD}")))
        .count();
    assert_eq!(compares, 2);
}

/// A review of a head that a force push replaced counts toward
/// `max_reviews`, even if that head changed something else; a replaced head
/// that GitHub no longer has counts none, and fails nothing.
#[tokio::test]
async fn reviews_of_replaced_heads_count_toward_the_limit() {
    for gone in [false, true] {
        replaced_heads_count(gone).await;
    }
}

async fn replaced_heads_count(gone: bool) {
    let server = serve(Pull {
        old: compared(&patch(4, "resolved")),
        compares: 2,
        ..Pull::default()
    })
    .await;
    let empty = json!({ "check_runs": [], "statuses": [] });
    let answer = if gone {
        ResponseTemplate::new(422)
    } else {
        ResponseTemplate::new(200).set_body_json(empty)
    };
    for name in [
        format!("commits/{OTHER}/check-runs"),
        format!("commits/{OTHER}/status"),
    ] {
        get(&name)
            .and(query_param("page", "1"))
            .respond_with(answer.clone())
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("checkSuites"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "commits": { "nodes": [] } } }
        } })))
        .mount(&server)
        .await;
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&[
            "--json",
            "ready",
            "octo/repo#7",
            "--bot",
            "claude",
            "--max-reviews",
            "claude=1",
        ])
        .await
        .unwrap();
    let readiness: Value = serde_json::from_str(&text).unwrap();
    let claude = &readiness["bots"][0];
    assert_eq!(claude["reviews"], 1, "{text}");
    assert_eq!(claude["ready"], true, "{text}");
}

/// Once every bot has as many reviews as its `max_reviews`, the checks of the
/// heads that force pushes replaced are not read.
#[tokio::test]
async fn reads_no_replaced_heads_past_the_limit() {
    let server = serve(Pull::default()).await;
    get(&format!("commits/{HEAD}/check-runs"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(claude_check()))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("checkSuites"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "commits": { "nodes": [] } } }
        } })))
        .mount(&server)
        .await;
    for head in [OTHER] {
        get(&format!("commits/{head}/check-runs"))
            .respond_with(ResponseTemplate::new(500))
            .with_priority(1)
            .expect(0)
            .mount(&server)
            .await;
    }
    let setup = Setup::new(&server.uri());
    let text = setup
        .run(&[
            "--json",
            "ready",
            "octo/repo#7",
            "--bot",
            "claude",
            "--max-reviews",
            "claude=1",
        ])
        .await
        .unwrap();
    let readiness: Value = serde_json::from_str(&text).unwrap();
    // The head and the replaced head it changes the same as.
    assert_eq!(readiness["bots"][0]["reviews"], 2, "{text}");
}
