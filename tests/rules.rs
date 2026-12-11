//! `rlp rule`: adding, listing, promoting and removing rules.

mod common;

use std::fs;

use common::Setup;
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, VERSION};
use serde_json::{Value, json};

const PR: &str = "octo/repo#7";

fn entry(id: &str, kind: Kind, same_as: Option<&str>, rule: Option<&str>) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind,
        bot: Some("codex".into()),
        author: "chatgpt-codex-connector[bot]".into(),
        url: format!("u{id}"),
        path: Some("src/a.rs".into()),
        line: Some(3),
        commit: None,
        finding: format!("Finding {id}."),
        reason: Some(format!("Reason {id}.")),
        fixed_sha: None,
        same_as: same_as.map(Into::into),
        rule: rule.map(Into::into),
        at: "2026-12-11T10:00:00Z".parse().unwrap(),
    }
}

fn setup() -> Setup {
    let setup = Setup::new("http://127.0.0.1:9");
    let pr: PrRef = PR.parse().unwrap();
    let store = setup.store();
    for e in [
        entry("1", Kind::Rejected, None, None),
        entry("2", Kind::Rejected, Some("1"), None),
        entry("3", Kind::Fixed, None, None),
        entry("4", Kind::Rejected, None, Some("old")),
        entry("5", Kind::Rejected, Some("9"), None),
        Entry {
            bot: None,
            ..entry("7", Kind::Rejected, None, None)
        },
    ] {
        store.append(&pr, &e).unwrap();
    }
    setup
}

async fn err(setup: &Setup, args: &[&str]) -> String {
    format!("{:#}", setup.run(args).await.unwrap_err())
}

#[tokio::test]
async fn adds_lists_and_removes_rules() {
    let setup = setup();
    let out = setup
        .run(&[
            "rule",
            "add",
            "tests",
            "--description",
            "Unwrap in\ntests.",
            "--reply",
            "Fine in tests.",
            "--path",
            "tests/**",
            "--bot",
            "codex",
            "--example",
            "Avoid unwrap.",
        ])
        .await
        .unwrap();
    assert_eq!(out, "RULE tests user codex tests/**: Unwrap in tests.\n");
    let file = fs::read_to_string(setup.dir.path().join("rules.toml")).unwrap();
    assert!(file.starts_with("[[rule]]\nid = \"tests\"\n"), "{file}");

    let out = setup
        .run(&["rule", "add", "docs", "--description", "D", "--reply", "R"])
        .await
        .unwrap();
    assert_eq!(out, "RULE docs user - -: D\n");
    assert_eq!(
        err(
            &setup,
            &["rule", "add", "docs", "--description", "D", "--reply", "R"]
        )
        .await,
        "there is a user rule docs already"
    );
    assert_eq!(
        err(&setup, &["rule", "rm", "docs", "--repo"]).await,
        "not in a git repository"
    );

    let out = setup.run(&["--json", "rule", "list"]).await.unwrap();
    let rules: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        rules,
        [
            json!({ "scope": "user", "id": "tests", "description": "Unwrap in\ntests.",
                    "reply": "Fine in tests.", "bot": "codex", "path": "tests/**",
                    "example": "Avoid unwrap." }),
            json!({ "scope": "user", "id": "docs", "description": "D", "reply": "R" }),
        ]
    );
    let out = setup.run(&["rule", "rm", "tests"]).await.unwrap();
    assert_eq!(out, "RULE tests user codex tests/**: Unwrap in tests.\n");
    let out = setup.run(&["rule", "list"]).await.unwrap();
    assert_eq!(out, "RULE docs user - -: D\n");
    assert_eq!(
        err(&setup, &["rule", "rm", "tests"]).await,
        "there is no user rule tests"
    );
}

#[tokio::test]
async fn keeps_rules_in_the_repository() {
    let setup = setup();
    fs::create_dir(setup.dir.path().join(".git")).unwrap();
    let out = setup
        .run(&[
            "rule",
            "add",
            "a",
            "--description",
            "D",
            "--reply",
            "R",
            "--repo",
        ])
        .await
        .unwrap();
    assert_eq!(out, "RULE a repository - -: D\n");
    setup
        .run(&["rule", "add", "a", "--description", "Mine", "--reply", "R"])
        .await
        .unwrap();
    assert!(
        setup
            .dir
            .path()
            .join(".github/review-loop-rules.toml")
            .exists()
    );
    let out = setup.run(&["rule", "list"]).await.unwrap();
    assert_eq!(out, "RULE a user - -: Mine\nRULE a repository - -: D\n");
    let out = setup.run(&["rule", "rm", "a", "--repo"]).await.unwrap();
    assert_eq!(out, "RULE a repository - -: D\n");
}

#[tokio::test]
async fn promotes_rejected_findings() {
    let setup = setup();
    // A repeat is promoted from the finding it repeats.
    let out = setup
        .run(&["--json", "rule", "promote", PR, "2", "first"])
        .await
        .unwrap();
    let rule: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        rule,
        json!({ "scope": "user", "id": "first", "description": "Reason 1.",
                "reply": "Reason 1.", "bot": "codex", "example": "Finding 1." })
    );
    let out = setup
        .run(&[
            "rule",
            "promote",
            PR,
            "1",
            "second",
            "--description",
            "Ones.",
            "--reply",
            "No.",
            "--any-bot",
            "--path",
            "src/**",
        ])
        .await
        .unwrap();
    assert_eq!(out, "RULE second user - src/**: Ones.\n");
    let out = setup
        .run(&["rule", "promote", PR, "1", "third", "--bot", "sourcery"])
        .await
        .unwrap();
    assert_eq!(out, "RULE third user sourcery -: Reason 1.\n");
    let out = setup
        .run(&["rule", "promote", PR, "7", "fourth", "--any-bot"])
        .await
        .unwrap();
    assert_eq!(out, "RULE fourth user - -: Reason 7.\n");

    for (id, message) in [
        ("3", "finding 3 is not a rejected finding of its own"),
        ("4", "finding 4 is not a rejected finding of its own"),
        ("5", "can't find the finding that 5 repeats"),
        ("6", "finding 6 of octo/repo#7 is not recorded"),
        (
            "7",
            "finding 7 is not of a known bot: name one with --bot, or use --any-bot",
        ),
    ] {
        assert_eq!(
            err(&setup, &["rule", "promote", PR, id, "x"]).await,
            message
        );
    }
}

#[tokio::test]
async fn lists_findings_a_rule_answered() {
    let setup = setup();
    let out = setup.run(&["list", PR]).await.unwrap();
    assert!(
        out.contains("RULE 4 src/a.rs:3 rule old: Reason 4.\n"),
        "{out}"
    );
}

#[tokio::test]
async fn refuses_invalid_rules_files() {
    let setup = setup();
    fs::write(setup.dir.path().join("rules.toml"), "x = 1").unwrap();
    let message = err(&setup, &["rule", "list"]).await;
    assert!(message.starts_with("invalid rules in "), "{message}");
}
