//! `rlp recent`: the pull requests that commands worked on.

mod common;

use common::Setup;
use review_loop::cli::{self, Cli};
use review_loop::store::Session;
use serde_json::Value;

use clap::Parser;

/// Runs `rlp` with `args` in a session of Claude Code; no GitHub answers.
async fn run(setup: &Setup, args: &[&str]) -> String {
    let config = setup.dir.path().join("config.toml");
    let mut all = vec!["rlp", "--config", config.to_str().unwrap()];
    all.extend_from_slice(args);
    let env = cli::Env {
        session: Some(Session {
            agent: "claude".into(),
            id: "abc".into(),
        }),
        ..setup.env()
    };
    let mut out = Vec::new();
    let _ = cli::execute(&Cli::parse_from(all), &env, &mut out).await;
    String::from_utf8(out).unwrap()
}

#[tokio::test]
async fn lists_what_commands_worked_on() {
    let setup = Setup::new("http://127.0.0.1:1");
    let used = async || {
        let out = setup.run(&["--json", "recent"]).await.unwrap();
        let uses = out.lines().map(|l| serde_json::from_str(l).unwrap());
        let mut prs: Vec<String> = uses
            .map(|u: Value| u["pr"].as_str().unwrap().to_owned())
            .collect();
        prs.sort();
        prs
    };
    // What only shows a pull request does not count, nor does the gate.
    for args in [
        &["ready", "o/r#1", "--max-age", "60"][..],
        &["report", "o/r#1", "--max-age", "60"],
        &["status", "o/r#1", "--max-age", "60"],
        &["bots", "o/r#1"],
        &["list", "o/r#1"],
        &["gate", "o/r#1"],
    ] {
        run(&setup, args).await;
    }
    assert_eq!(used().await, Vec::<String>::new());

    for args in [
        &["ready", "o/r#10"][..],
        &["report", "o/r#11"],
        &["status", "o/r#12"],
        &["merge", "o/r#13"],
        &["watch", "o/r#14", "--timeout", "0"],
        &["reject", "o/r#15", "1", "--reason", "no"],
        &["fixed", "o/r#16", "1"],
        &["record", "o/r#17", "1"],
        &["check", "o/r#18"],
        &["request", "o/r#19"],
        &["waive", "o/r#20", "codex"],
        &["rule", "promote", "o/r#21", "1", "x"],
    ] {
        run(&setup, args).await;
    }
    let all: Vec<String> = (10..=21).map(|n| format!("o/r#{n}")).collect();
    assert_eq!(used().await, all);
}

#[tokio::test]
async fn tells_the_directory_and_the_session() {
    let setup = Setup::new("http://127.0.0.1:1");
    run(&setup, &["ready", "o/r#1"]).await;
    let _ = setup.run(&["ready", "o/r#2"]).await;
    let out = setup.run(&["recent"]).await.unwrap();
    let dir = setup.dir.path().display().to_string();
    let lines: Vec<&str> = out.lines().map(|l| l.split_once(' ').unwrap().1).collect();
    assert_eq!(
        lines,
        [format!("o/r#2 - {dir}"), format!("o/r#1 claude abc {dir}")]
    );

    let out = setup.run(&["--json", "recent"]).await.unwrap();
    let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!(last["session"]["agent"], "claude");
    assert_eq!(last["session"]["id"], "abc");
    assert_eq!(last["directory"], dir);
}
