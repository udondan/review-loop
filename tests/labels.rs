//! Labels that switch bots on and off for a pull request, and the
//! repository's list of bots read in a checkout.

mod common;

use common::{Setup, serve_editors, threads_page};
use review_loop::cli::NotReady;
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HEAD: &str = "abc123def";

/// The pull request: Codex found nothing in the head, nothing else took
/// part.
struct Pull {
    /// `.github/review-loop.toml` of the base branch; `None` if there is none.
    config: Option<&'static str>,
    labels: &'static [&'static str],
    /// Who added each label; a label without one has no event.
    added_by: &'static [(&'static str, &'static str)],
    /// The status GitHub answers to adding a label.
    add_status: u16,
    /// The head branch.
    branch: &'static str,
}

impl Default for Pull {
    fn default() -> Self {
        Self {
            config: None,
            labels: &[],
            added_by: &[],
            add_status: 200,
            branch: "feature",
        }
    }
}

/// Serves `pull`. Only `owner` may write.
async fn serve(pull: Pull) -> MockServer {
    let server = MockServer::start().await;
    let labels: Vec<Value> = pull.labels.iter().map(|l| json!({ "name": l })).collect();
    Mock::given(method("GET"))
        .and(path("/repos/octo/repo/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD, "ref": pull.branch,
                        "repo": { "full_name": "octo/repo" } },
                    "base": { "ref": "main", "repo": { "full_name": "octo/repo" } },
                    "state": "open", "labels": labels }),
        ))
        .mount(&server)
        .await;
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
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&json!([]), None)))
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
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("HEAD_REF_FORCE_PUSHED_EVENT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "timelineItems": {
                "pageInfo": { "hasNextPage": false, "endCursor": null },
                "nodes": [],
            } } }
        } })))
        .mount(&server)
        .await;
    let events: Vec<Value> = pull
        .added_by
        .iter()
        .map(|(label, login)| {
            json!({ "event": "labeled", "actor": { "login": login }, "label": { "name": label } })
        })
        .collect();
    let codex = json!({ "id": 12, "user": { "login": "chatgpt-codex-connector[bot]" },
        "body": "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
        "html_url": "u12", "created_at": "2026-12-11T12:30:00Z" });
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", json!([codex])),
        ("pulls/7/reviews", json!([])),
        ("issues/7/events", json!(events)),
        (&check_runs, json!({ "check_runs": [] })),
        (&status, json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/octo/repo/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    for (login, permission) in [("owner", "write"), ("stranger", "read")] {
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
    Mock::given(method("POST"))
        .and(path("/repos/octo/repo/issues/7/labels"))
        .respond_with(ResponseTemplate::new(pull.add_status).set_body_json(json!([])))
        .mount(&server)
        .await;
    server
}

/// The labels added to and removed from pull request 7.
async fn changed(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().starts_with("/repos/octo/repo/issues/7/labels"))
        .map(|r| match r.method.as_str() {
            "POST" => {
                let body: Value = serde_json::from_slice(&r.body).unwrap();
                format!("+{}", body["labels"][0].as_str().unwrap())
            }
            _ => format!("-{}", r.url.path().rsplit('/').next().unwrap()),
        })
        .collect()
}

/// A personal list for the repository, without the bots that would ask for
/// a review in these tests.
fn personal(server: &MockServer, personal: &str) -> Setup {
    let setup = Setup::new(&server.uri());
    setup.configure(&format!("ready.bots = {personal}\n"));
    setup
}

/// The repository names more bots than the personal list: the label that
/// switches the missing one off is added, so the gate waits for the same
/// bots, and `watch` says so once.
#[tokio::test]
async fn watch_adds_the_labels_of_the_personal_list() {
    let repo = "ready.bots = [\"codex\", \"gemini\", \"nobot\"]\n";
    let server = serve(Pull {
        config: Some(repo),
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\"]");
    let text = setup.run(&["watch", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
         LABELED rlp:gemini:off\n\
         WARNING .github/review-loop.toml of main names the bot nobot, which isn't enabled \
         here; it is left out\n\
         WARNING gemini is in ready.bots of the repository, but not in your user list: \
         rlp:gemini:off switches it off\n\
         BOT codex ready clean 1/1 u12\n\
         BOT gemini waived waiting 0/1 -\n\
         READY\n"
        ),
    );
    assert_eq!(changed(&server).await, ["+rlp:gemini:off"]);

    let server = serve(Pull {
        config: Some(repo),
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\"]");
    let text = setup
        .run(&["watch", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    assert!(text.contains("\nWOULD_LABEL rlp:gemini:off\n"), "{text}");
    assert_eq!(changed(&server).await, Vec::<String>::new());

    // Without write access, the gate decides without the label.
    let server = serve(Pull {
        config: Some(repo),
        add_status: 403,
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\"]");
    let text = setup.run(&["watch", "octo/repo#7"]).await.unwrap();
    assert!(
        text.contains("\nWARNING can't add rlp:gemini:off: "),
        "{text}"
    );
}

/// A dry run that polls more than once says what it would label, and each
/// warning, once.
#[tokio::test]
async fn watch_says_each_label_once() {
    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\", \"gemini\"]\n"),
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\", \"sourcery\"]");
    let args = [
        "watch",
        "octo/repo#7",
        "--dry-run",
        "--interval",
        "0",
        "--timeout",
        "1",
    ];
    let (result, text) = setup.run_out(&args).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text.matches("WOULD_LABEL rlp:sourcery:on\n").count(),
        1,
        "{text}"
    );
    assert_eq!(
        text.matches("WOULD_LABEL rlp:gemini:off\n").count(),
        1,
        "{text}"
    );
    assert_eq!(text.matches("WARNING gemini").count(), 1, "{text}");
    assert!(text.ends_with("TIMEOUT\n"), "{text}");
    assert_eq!(changed(&server).await, Vec::<String>::new());
}

/// A bot only in the personal list is switched on; a bot that has a label
/// already keeps it.
#[tokio::test]
async fn request_adds_the_labels_of_the_personal_list() {
    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\", \"gemini\"]\n"),
        labels: &["rlp:gemini:on"],
        added_by: &[("rlp:gemini:on", "owner")],
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\", \"sourcery\"]");
    setup.configure("bots.sourcery.request.mode = \"off\"\nbots.gemini.request.mode = \"off\"\n");
    let text = setup.run(&["request", "octo/repo#7"]).await.unwrap();
    assert_eq!(
        text,
        "LABELED rlp:sourcery:on\n\
         SKIPPED codex done\n\
         SKIPPED gemini off\n\
         SKIPPED sourcery off\n"
    );
    let json = setup
        .run(&["--json", "request", "octo/repo#7"])
        .await
        .unwrap();
    assert!(json.contains("{\"labeled\":\"rlp:sourcery:on\"}"), "{json}");
    assert_eq!(
        changed(&server).await,
        ["+rlp:sourcery:on", "+rlp:sourcery:on"]
    );
    // A dry run adds nothing.
    let text = setup
        .run(&["request", "octo/repo#7", "--dry-run"])
        .await
        .unwrap();
    assert!(!text.contains("LABELED"), "{text}");

    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\", \"gemini\"]\n"),
        labels: &["rlp:gemini:on"],
        add_status: 403,
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\", \"sourcery\"]");
    setup.configure("bots.sourcery.request.mode = \"off\"\nbots.gemini.request.mode = \"off\"\n");
    let text = setup.run(&["request", "octo/repo#7"]).await.unwrap();
    assert!(text.starts_with("SKIPPED codex done\n"), "{text}");
}

/// Labels of someone with write access switch bots on and off; off wins,
/// and labels that switch nothing are reported.
#[tokio::test]
async fn labels_switch_bots_for_ready() {
    let server = serve(Pull {
        labels: &[
            "rlp:gemini:on",
            "rlp:codex:off",
            "rlp:sourcery:on",
            "rlp:greptile:on",
            "rlp:nobot:on",
            "rlp:claude:on",
            "rlp:claude:off",
            "bug",
        ],
        added_by: &[
            ("rlp:gemini:on", "owner"),
            ("rlp:codex:off", "owner"),
            ("rlp:sourcery:on", "stranger"),
            ("rlp:claude:on", "owner"),
            ("rlp:claude:off", "owner"),
        ],
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\"]");
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert_eq!(
        text,
        format!(
            "HEAD {HEAD}\n\
             WARNING rlp:codex:off switches off codex, which the pull request waits for otherwise\n\
             WARNING rlp:sourcery:on switches nothing: no one with write access added it\n\
             WARNING rlp:greptile:on switches nothing: no one with write access added it\n\
             WARNING rlp:nobot:on switches nothing: no bot nobot is enabled\n\
             BOT claude waived waiting 0/1 -\n\
             BOT codex waived clean 1/1 u12\n\
             BOT gemini waiting waiting 0/1 -\n\
             NOT_READY\n"
        )
    );
    // An explicit list is the base; the labels still apply, and nothing is added.
    let (result, text) = setup
        .run_out(&["ready", "octo/repo#7", "--bot", "codex"])
        .await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.contains("BOT gemini waiting"), "{text}");
    assert_eq!(changed(&server).await, Vec::<String>::new());
}

/// The repository's list must be a list of names.
#[tokio::test]
async fn rejects_a_bad_repository_list() {
    for (config, error) in [
        ("ready = [", "can't parse .github/review-loop.toml of main"),
        (
            "ready.bots = \"codex\"",
            ".github/review-loop.toml of main: ready.bots must be a list of names",
        ),
    ] {
        let server = serve(Pull {
            config: Some(config),
            ..Pull::default()
        })
        .await;
        let setup = personal(&server, "[\"codex\"]");
        let err = setup.run(&["ready", "octo/repo#7"]).await.unwrap_err();
        assert!(format!("{err:#}").contains(error), "{err:#}");
    }
    // A file without a list, or with only unknown bots, leaves the personal list.
    for config in ["ready.clean_streak = 1", "ready.bots = [\"nobot\"]"] {
        let server = serve(Pull {
            config: Some(config),
            ..Pull::default()
        })
        .await;
        let setup = personal(&server, "[\"codex\"]");
        let text = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
        assert!(
            text.ends_with("BOT codex ready clean 1/1 u12\nREADY\n"),
            "{text}"
        );
    }
    // `--bot` overrides a list that names an unknown bot, so it isn't read.
    let server = serve(Pull::default()).await;
    let setup = personal(&server, "[\"nobot\"]");
    let err = setup.run(&["ready", "octo/repo#7"]).await.unwrap_err();
    assert!(format!("{err:#}").contains("nobot"), "{err:#}");
    let args = ["ready", "octo/repo#7", "--bot", "codex"];
    let text = setup.run(&args).await.unwrap();
    assert!(
        text.ends_with("BOT codex ready clean 1/1 u12\nREADY\n"),
        "{text}"
    );
}

/// `rlp bots --pr` switches bots with labels, and the list shows which
/// bots a label switched.
#[tokio::test]
async fn bots_switch_with_labels() {
    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\", \"gemini\"]\n"),
        labels: &["rlp:gemini:off", "bug"],
        added_by: &[("rlp:gemini:off", "owner")],
        ..Pull::default()
    })
    .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&server)
        .await;
    let setup = personal(&server, "[\"codex\", \"gemini\"]");
    setup.configure("bots.sourcery.ready.required = true\n");
    let text = setup
        .run(&["bots", "on", "claude", "--pr", "octo/repo#7"])
        .await
        .unwrap();
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| {
            ["codex", "gemini", "claude", "sourcery"].contains(&l.split(' ').nth(1).unwrap_or(""))
        })
        .collect();
    assert!(text.starts_with("SOURCE repo\n"), "{text}");
    assert!(lines.contains(&"OFF gemini label"), "{text}");
    assert!(lines.iter().any(|l| l.starts_with("ON codex ")), "{text}");
    setup
        .run(&["bots", "off", "codex", "--pr", "octo/repo#7"])
        .await
        .unwrap();
    setup
        .run(&["bots", "reset", "--pr", "octo/repo#7"])
        .await
        .unwrap();
    assert_eq!(
        changed(&server).await,
        [
            "+rlp:claude:on",
            "-rlp:claude:off",
            "+rlp:codex:off",
            "-rlp:codex:on",
            "-rlp:gemini:off",
        ]
    );

    // Without a label that switches bots off, there is none to remove.
    setup.configure("ready.off_label = \"\"\n");
    setup
        .run(&["bots", "on", "claude", "--pr", "octo/repo#7"])
        .await
        .unwrap();
    assert_eq!(changed(&server).await.last().unwrap(), "+rlp:claude:on");
    setup.configure("ready.on_label = \"\"\n");
    let err = setup
        .run(&["bots", "on", "claude", "--pr", "octo/repo#7"])
        .await
        .unwrap_err();
    assert_eq!(
        format!("{err:#}"),
        "no label switches a bot on: ready.on_label is empty"
    );
}

/// Without write access, `rlp bots` lists the bots without the labels it
/// would add.
#[tokio::test]
async fn bots_warn_when_a_label_fails() {
    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\", \"gemini\"]\n"),
        add_status: 403,
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\"]");
    let text = setup.run(&["bots", "octo/repo#7"]).await.unwrap();
    assert!(text.contains("OFF gemini label"), "{text}");
    let posted: Vec<String> = changed(&server).await;
    assert_eq!(posted, ["+rlp:gemini:off"]);
}

/// Without a list, the bots configured as required are on; a personal list
/// that differs from the repository's gets its labels.
#[tokio::test]
async fn bots_list_the_bots_of_the_pull_request() {
    let server = serve(Pull::default()).await;
    let setup = Setup::new(&server.uri());
    setup.configure("bots.sourcery.ready.required = true\n");
    let text = setup.run(&["bots", "octo/repo#7"]).await.unwrap();
    assert!(text.contains("\nON sourcery "), "{text}");

    let server = serve(Pull {
        config: Some("ready.bots = [\"codex\"]\n"),
        ..Pull::default()
    })
    .await;
    let setup = personal(&server, "[\"codex\", \"gemini\"]");
    // Without a label that switches bots on, a personal list adds none.
    setup.configure("ready.on_label = \"\"\n");
    setup.run(&["bots", "octo/repo#7"]).await.unwrap();
    assert_eq!(changed(&server).await, Vec::<String>::new());
    let setup = personal(&server, "[\"codex\", \"gemini\"]");
    let text = setup.run(&["bots", "octo/repo#7"]).await.unwrap();
    assert!(text.contains("\nON gemini label "), "{text}");
    assert_eq!(changed(&server).await, ["+rlp:gemini:on"]);
}

/// The repository's exceptions count for every command, not only for the
/// gate: no bot is waited for or asked.
#[tokio::test]
async fn waives_the_branches_of_the_repository() {
    let config = "ready.bots = [\"codex\", \"gemini\"]\nready.waive_branches = [\"release-*\"]\n";
    let pull = |branch| Pull {
        config: Some(config),
        branch,
        ..Pull::default()
    };
    let server = serve(pull("release-main")).await;
    let setup = personal(&server, "[\"codex\", \"gemini\"]");
    let ready = setup.run(&["ready", "octo/repo#7"]).await.unwrap();
    assert!(
        ready.contains("BOT gemini waived waiting 0/1 -\nREADY\n"),
        "{ready}"
    );
    let watch = ["watch", "octo/repo#7", "--request", "--dry-run"];
    let text = setup.run(&watch).await.unwrap();
    assert!(!text.contains("WOULD_REQUEST"), "{text}");
    assert!(text.ends_with("READY\n"), "{text}");
    let report = setup.run(&["report", "octo/repo#7"]).await.unwrap();
    assert!(
        report.contains("WAIVED all branch release-main\n"),
        "{report}"
    );
    // Whoever names the bots wants their reviews.
    let named = ["ready", "octo/repo#7", "--bot", "gemini"];
    let (result, text) = setup.run_out(&named).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.contains("BOT gemini waiting"), "{text}");

    let server = serve(pull("feature")).await;
    let setup = personal(&server, "[\"codex\", \"gemini\"]");
    let (result, text) = setup.run_out(&["ready", "octo/repo#7"]).await;
    assert!(result.unwrap_err().is::<NotReady>());
    assert!(text.contains("BOT gemini waiting"), "{text}");
    let report = setup.run(&["report", "octo/repo#7"]).await.unwrap();
    assert!(!report.contains("WAIVED"), "{report}");

    // Your own exceptions count too.
    setup.configure("ready.waive_branches = [\"feature\"]\n");
    let report = setup.run(&["report", "octo/repo#7"]).await.unwrap();
    assert!(report.contains("WAIVED all branch feature\n"), "{report}");
}
