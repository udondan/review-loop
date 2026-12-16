//! `rlp bots`: listing the bots and switching them on and off.

mod common;

use std::fs;
use std::path::PathBuf;

use common::{Setup, serve_editors, threads_page};
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, VERSION};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A configuration with four bots: codex and sourcery, gemini configured as
/// required, and mute, which rlp can't ask.
fn setup() -> Setup {
    setup_at("http://127.0.0.1:9")
}

/// `setup`, with GitHub at `api_url`.
fn setup_at(api_url: &str) -> Setup {
    let setup = Setup::new(api_url);
    for bot in [
        "claude",
        "coderabbit",
        "copilot",
        "cubic",
        "cursor",
        "graphite",
        "greptile",
        "qodo",
    ] {
        setup.configure(&format!("bots.{bot}.enabled = false\n"));
    }
    setup.configure(
        "bots.gemini.ready.required = true\n\
         bots.mute = { logins = [\"mute[bot]\"], request = { mode = \"off\" } }\n",
    );
    setup
}

/// Makes the directory of `setup` a git checkout of `remote`.
fn checkout(setup: &Setup, remote: &str) -> PathBuf {
    let git = setup.dir.path().join(".git");
    fs::create_dir(&git).unwrap();
    fs::write(
        git.join("config"),
        format!(
            "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = {remote}\n\
             [submodule \"child\"]\n\turl = https://github.com/octo/other.git\n"
        ),
    )
    .unwrap();
    git.join("review-loop.toml")
}

fn user_file(setup: &Setup) -> PathBuf {
    setup.dir.path().join("config.toml")
}

async fn err(setup: &Setup, args: &[&str]) -> String {
    format!("{:#}", setup.run(args).await.unwrap_err())
}

/// Without a choice, the required bots are on and the others count if they
/// take part.
#[tokio::test]
async fn lists_the_bots() {
    let setup = setup();
    let text = setup.run(&["bots"]).await.unwrap();
    assert_eq!(
        text,
        "SOURCE default\nAUTO codex\nON gemini\nAUTO mute\nAUTO sourcery\n"
    );
    let json: Value = serde_json::from_str(&setup.run(&["--json", "bots"]).await.unwrap()).unwrap();
    assert_eq!(
        json,
        json!({ "source": "default", "bots": [
            { "bot": "codex", "active": "auto", "can_request": true },
            { "bot": "gemini", "active": "on", "can_request": true },
            { "bot": "mute", "active": "auto", "can_request": false },
            { "bot": "sourcery", "active": "auto", "can_request": true },
        ] })
    );
}

/// Outside a checkout, a change goes to the user configuration and keeps
/// what else is there; the first one starts from the required bots.
#[tokio::test]
async fn switches_the_bots_in_the_user_configuration() {
    let setup = setup();
    let file = user_file(&setup);
    let text = setup.run(&["bots", "on", "codex"]).await.unwrap();
    assert_eq!(
        text,
        format!(
            "SOURCE user {}\nON codex\nON gemini\nOFF mute\nOFF sourcery\n",
            file.display()
        )
    );
    let config = fs::read_to_string(&file).unwrap();
    assert!(config.contains("bots.mute = "), "{config}");
    assert!(
        config.contains("bots = [\"codex\", \"gemini\"]"),
        "{config}"
    );
    let text = setup.run(&["bots", "off", "gemini"]).await.unwrap();
    assert!(text.contains("\nON codex\nOFF gemini\n"), "{text}");
    assert_eq!(
        err(&setup, &["bots", "off", "codex", "--global"]).await,
        "no bot would be active; `rlp bots reset` goes back to the bots that take part"
    );
    let text = setup.run(&["bots", "reset"]).await.unwrap();
    assert!(text.starts_with("SOURCE default\n"), "{text}");
    let config = fs::read_to_string(&file).unwrap();
    assert!(!config.contains("codex"), "{config}");
    assert!(config.contains("bots.mute = "), "{config}");
}

/// The local file overrides the user configuration for pull requests of the
/// checkout, starts from the bots active without it and goes away on reset.
#[tokio::test]
async fn switches_the_bots_of_the_checkout() {
    let server = MockServer::start().await;
    // A token that may not read the checks of one of them reads no other
    // checks there.
    Mock::given(method("GET"))
        .and(path(format!("/repos/octo/other/commits/{HEAD}/check-runs")))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    for repo in ["octo/repo", "octo/other"] {
        serve(&server, repo, [json!([]), json!([]), json!([]), json!([])]).await;
    }
    let setup = setup_at(&server.uri());
    setup.configure("ready.bots = [\"codex\", \"sourcery\"]\n");
    let local = checkout(&setup, "https://github.com/octo/repo.git");
    let text = setup
        .run(&["bots", "off", "sourcery", "--local"])
        .await
        .unwrap();
    assert_eq!(
        text,
        format!(
            "SOURCE local {}\nON codex\nOFF gemini\nOFF mute\nOFF sourcery\n",
            local.display()
        )
    );
    assert_eq!(
        fs::read_to_string(&local).unwrap(),
        "[ready]\nbots = [\"codex\"]\n"
    );
    // Once there, the local file takes the changes.
    setup.run(&["bots", "on", "gemini"]).await.unwrap();
    assert_eq!(
        fs::read_to_string(&local).unwrap(),
        "[ready]\nbots = [\"codex\", \"gemini\"]\n"
    );
    let text = setup.run(&["bots", "octo/repo#7"]).await.unwrap();
    assert!(text.starts_with("SOURCE local "), "{text}");
    // It does not count for another repository, not even for a submodule.
    let text = setup.run(&["bots", "octo/other#7"]).await.unwrap();
    assert!(text.starts_with("SOURCE user "), "{text}");
    setup.run(&["bots", "reset", "--local"]).await.unwrap();
    assert!(!local.exists());
    let text = setup.run(&["bots"]).await.unwrap();
    assert!(text.starts_with("SOURCE user "), "{text}");
    // A local choice switched back to the bots active without it goes, as
    // by a reset.
    setup
        .run(&["bots", "off", "sourcery", "--local"])
        .await
        .unwrap();
    assert!(local.exists());
    let text = setup.run(&["bots", "on", "sourcery"]).await.unwrap();
    assert!(!local.exists());
    assert!(text.starts_with("SOURCE user "), "{text}");
}

#[tokio::test]
async fn rejects_bad_changes() {
    let setup = setup();
    assert_eq!(
        err(&setup, &["bots", "on", "nobody"]).await,
        "unknown bot nobody"
    );
    assert_eq!(
        err(&setup, &["bots", "on", "codex", "--local"]).await,
        "not in a git checkout, so there is no local file"
    );
    let local = checkout(&setup, "git@github.com:octo/repo");
    fs::write(&local, "store.dir = \"x\"\n").unwrap();
    assert!(
        err(&setup, &["bots"])
            .await
            .ends_with("only ready.bots can be set there"),
    );
    fs::write(&local, "ready.bots = \"codex\"\n").unwrap();
    assert!(
        err(&setup, &["bots"])
            .await
            .contains("ready.bots must be a list of names: "),
    );
    // A reset clears even a broken list.
    setup.run(&["bots", "reset", "--local"]).await.unwrap();
    assert!(!local.exists());
    assert!(
        setup
            .run(&["bots", "on", "codex", "--local", "--global"])
            .await
            .is_err()
    );
}

/// A saved name of a bot that was disabled since fails the list like
/// `ready`, and `bots off` still removes it. A bot that reviews every push by
/// itself can't be asked.
#[tokio::test]
async fn handles_a_disabled_and_an_automatic_bot() {
    let setup = setup();
    setup.configure("bots.solo = { logins = [\"solo[bot]\"], request = { mode = \"auto\" } }\n");
    setup
        .run(&["bots", "on", "codex", "sourcery"])
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&setup.run(&["--json", "bots"]).await.unwrap()).unwrap();
    let solo = json["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot"] == "solo")
        .unwrap();
    assert_eq!(solo["can_request"], false, "{json}");
    let file = user_file(&setup);
    let config = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("bots.sourcery.enabled = false\n{config}")).unwrap();
    assert_eq!(
        err(&setup, &["bots"]).await,
        "ready.bots of the user configuration: unknown bot sourcery"
    );
    let text = setup.run(&["bots", "off", "sourcery"]).await.unwrap();
    assert!(text.contains("\nON codex\n"), "{text}");
    assert!(!text.contains("sourcery"), "{text}");
}

/// Without bots active elsewhere, the local file starts from the bots
/// configured as required.
#[tokio::test]
async fn starts_the_checkout_from_the_required_bots() {
    let setup = setup();
    let local = checkout(&setup, "https://github.com/octo/repo.git");
    setup
        .run(&["bots", "on", "codex", "--local"])
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(&local).unwrap(),
        "[ready]\nbots = [\"codex\", \"gemini\"]\n"
    );
}

const HEAD: &str = "abc123def";

/// Serves pull request 7 of `repo` with head `HEAD`: `comments`, `reviews`
/// and `threads`, no checks of the head, and `commits`, the check suites of
/// each commit as the GraphQL API answers.
async fn serve(server: &MockServer, repo: &str, [comments, reviews, threads, commits]: [Value; 4]) {
    Mock::given(method("GET"))
        .and(path(format!("/repos/{repo}/pulls/7")))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "head": { "sha": HEAD }, "base": { "ref": "main" }, "state": "open" }),
        ))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/{repo}/commits/{HEAD}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({ "commit": { "committer": { "date": "2026-12-11T12:00:00Z" } } }),
        ))
        .mount(server)
        .await;
    serve_editors(server, &[], &[]).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("reviewThreads"))
        .respond_with(ResponseTemplate::new(200).set_body_json(threads_page(&threads, None)))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("checkSuites"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {
            "repository": { "pullRequest": { "commits": { "nodes": commits } } }
        } })))
        .mount(server)
        .await;
    // No force push replaced a head.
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
    let check_runs = format!("commits/{HEAD}/check-runs");
    let status = format!("commits/{HEAD}/status");
    for (name, body) in [
        ("issues/7/comments", comments),
        ("pulls/7/reviews", reviews),
        (&check_runs, json!({ "check_runs": [] })),
        (&status, json!({ "statuses": [] })),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/{repo}/{name}")))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
}

/// A commit of the pull request with one check run of `app`.
fn commit(oid: &str, app: &str, run: &Value) -> Value {
    json!({ "commit": { "oid": oid, "checkSuites": { "nodes": [
        { "app": { "slug": app }, "checkRuns": { "nodes": [run] } },
    ] } } })
}

/// With a pull request, each bot that is active or took part shows how it
/// reviewed it: one round per reviewed commit, and its findings.
#[tokio::test]
async fn shows_how_each_bot_reviewed_the_pull_request() {
    let server = MockServer::start().await;
    let codex = |id: u64, body: &str, at: &str| {
        json!({ "id": id, "user": { "login": "chatgpt-codex-connector[bot]" }, "body": body,
                "html_url": format!("u{id}"), "created_at": at, "updated_at": at })
    };
    let comments = json!([
        codex(
            10,
            "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
            "2026-12-11T12:30:00Z"
        ),
        // A later review of the same commit replaces it.
        codex(
            11,
            "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `0ff1ce0`",
            "2026-12-11T11:30:00Z"
        ),
        // An earlier review of the head counts in the later one.
        codex(
            15,
            "Codex Review: Didn't find any major issues.\n\n**Reviewed commit:** `abc123d`",
            "2026-12-11T12:10:00Z",
        ),
        // A comment that reports no result, and one of a person.
        codex(
            13,
            "To use Codex here, create an environment.",
            "2026-12-11T10:00:00Z"
        ),
        json!({ "id": 14, "user": { "login": "someone" }, "body": "Looks good.",
                "html_url": "u14", "created_at": "2026-12-11T10:00:00Z" }),
        codex(
            12,
            "You have reached your Codex usage limits for code reviews.",
            "2026-12-11T11:00:00Z"
        ),
        // A bot that is reviewing the head still owes a result.
        json!({ "id": 16, "user": { "login": "sourcery-ai[bot]" }, "body": "Review under way.",
                "html_url": "u16", "created_at": "2026-12-11T12:20:00Z" }),
    ]);
    let reviews = json!([{ "id": 20, "user": { "login": "chatgpt-codex-connector[bot]" },
        "body": "### 💡 Codex Review\n\n**Reviewed commit:** `0ff1ce0`", "html_url": "u20",
        "submitted_at": "2026-12-11T11:40:00Z", "commit_id": "0ff1ce0aa", "state": "COMMENTED" }]);
    let threads = json!([{ "id": "T30", "isResolved": false, "path": "src/lib.rs", "line": 3,
        "originalLine": 3, "comments": { "nodes": [{
            "databaseId": 30, "author": { "login": "chatgpt-codex-connector[bot]" },
            "body": "A bug.", "url": "u30", "createdAt": "2026-12-11T11:20:00Z",
            "originalCommit": { "oid": "0ff1ce0aa" },
        }] } }]);
    let greptile = |status: &str, title: &str| {
        json!({ "databaseId": 40, "name": "Greptile Review", "status": status,
                "conclusion": (status == "COMPLETED").then_some("SUCCESS"), "url": "u40",
                "completedAt": (status == "COMPLETED").then_some("2026-12-11T11:10:00Z"),
                "title": title, "summary": "" })
    };
    let commits = json!([
        commit(
            "0ff1ce0aa",
            "greptile-apps",
            &greptile("COMPLETED", "1 comment added")
        ),
        commit(HEAD, "greptile-apps", &greptile("IN_PROGRESS", "Reviewing")),
    ]);
    serve(&server, "octo/repo", [comments, reviews, threads, commits]).await;
    let setup = Setup::new(&server.uri());
    setup.configure(
        "bots.greptile.enabled = true\nready.bots = [\"codex\", \"greptile\", \"sourcery\"]\n\
         bots.sourcery.working = [{ in = \"issue_comments\", when = { body_regex = \"under way\" } }]\n\
         bots.codex.ready.max_reviews = 3\n",
    );
    let pr: PrRef = "octo/repo#7".parse().unwrap();
    setup.store().append(&pr, &rejected("31")).unwrap();
    let text = setup.run(&["bots", "octo/repo#7"]).await.unwrap();
    // What it read, `--max-age` takes from the store.
    let kept = ["bots", "octo/repo#7", "--max-age", "600"];
    assert_eq!(setup.run(&kept).await.unwrap(), text);
    let active: Vec<&str> = text.lines().filter(|l| l.starts_with("ON ")).collect();
    assert_eq!(
        active,
        [
            "ON codex clean passed 2/3 pending 0 findings 2 open 1 max_reviews 3",
            "ON greptile waiting passed 1/1 pending 1 findings 0 open 0",
            "ON sourcery reviewing passed 0/0 pending 1 findings 0 open 0",
        ],
        "{text}"
    );
    let json: Value =
        serde_json::from_str(&setup.run(&["--json", "bots", "octo/repo#7"]).await.unwrap())
            .unwrap();
    let codex = json["bots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bot| bot["bot"] == "codex")
        .unwrap();
    assert_eq!(
        codex["review"],
        json!({ "state": "clean",
                "rounds": { "clean": 1, "findings": 1, "quota": 1, "error": 0, "declined": 0,
                            "pending": 0 },
                "findings": { "total": 2, "open": 1 }, "max_reviews": 3 }),
    );
}

/// A finding of codex that was rejected.
fn rejected(id: &str) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind: Kind::Rejected,
        bot: Some("codex".into()),
        author: "chatgpt-codex-connector[bot]".into(),
        url: format!("u{id}"),
        path: Some("src/old.rs".into()),
        line: Some(1),
        commit: Some("old".into()),
        finding: "Old.".into(),
        reason: Some("Not a bug.".into()),
        fixed_sha: None,
        same_as: None,
        rule: None,
        at: "2026-12-11T10:00:00Z".parse().unwrap(),
    }
}
