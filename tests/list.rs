use std::fs;
use std::path::Path;

use assert_cmd::Command;
use predicates::prelude::*;
use predicates::str::contains;
use review_loop::pr_ref::PrRef;
use review_loop::store::{Entry, Kind, Source, Store, VERSION};
use tempfile::TempDir;

/// A temporary directory with a configuration that keeps the store in it.
struct Setup {
    dir: TempDir,
}

impl Setup {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let config = format!("store.dir = {:?}\n", dir.path().join("store"));
        fs::write(dir.path().join("config.toml"), config).unwrap();
        Self { dir }
    }

    fn config(&self) -> std::path::PathBuf {
        self.dir.path().join("config.toml")
    }

    fn store(&self) -> Store {
        Store::new(self.dir.path().join("store"))
    }

    fn rlp(&self, cwd: &Path) -> Command {
        let mut cmd = Command::cargo_bin("rlp").unwrap();
        // rlp updates its plugins from its data directory: never the real one.
        cmd.current_dir(cwd)
            .env("HOME", self.dir.path())
            .env("XDG_DATA_HOME", self.dir.path().join("data"))
            .arg("--config")
            .arg(self.config());
        cmd
    }
}

fn entry(id: &str, kind: Kind, same_as: Option<&str>) -> Entry {
    Entry {
        v: VERSION,
        id: id.into(),
        source: Source::Thread,
        kind,
        bot: Some("codex".into()),
        author: "chatgpt-codex-connector[bot]".into(),
        url: format!("https://github.com/octo/repo/pull/7#discussion_r{id}"),
        path: Some("src/lib.rs".into()),
        line: Some(3),
        commit: None,
        finding: "The cache is never cleared.".into(),
        reason: (kind == Kind::Rejected).then(|| "Cleared on restart.".into()),
        fixed_sha: (kind == Kind::Fixed).then(|| "abc1234".into()),
        same_as: same_as.map(Into::into),
        rule: None,
        at: "2026-12-11T12:00:00Z".parse().unwrap(),
    }
}

fn fill(store: &Store) {
    let pr: PrRef = "octo/repo#7".parse().unwrap();
    let issue = Entry {
        source: Source::IssueComment,
        path: None,
        line: None,
        reason: Some("Cleared\n  on\u{1b}[2J re\u{202e}start.".into()),
        ..entry("21", Kind::Rejected, None)
    };
    let file_only = Entry {
        line: None,
        ..entry("22", Kind::Fixed, None)
    };
    let no_sha = Entry {
        fixed_sha: None,
        ..entry("23", Kind::Fixed, None)
    };
    for e in [
        entry("1", Kind::Rejected, None),
        entry("2", Kind::Rejected, Some("1")),
        entry("3", Kind::Rejected, Some("9")),
        entry("4", Kind::Fixed, None),
        issue,
        file_only,
        no_sha,
    ] {
        store.append(&pr, &e).unwrap();
    }
}

#[test]
fn lists_entries_as_text() {
    let setup = Setup::new();
    fill(&setup.store());
    setup
        .rlp(setup.dir.path())
        .args(["list", "https://github.com/Octo/Repo/pull/7"])
        .assert()
        .success()
        .stdout(
            "REJECTED 1 src/lib.rs:3 Cleared on restart.\n\
             REPEAT 2 src/lib.rs:3 same as 1: Cleared on restart.\n\
             REPEAT 3 src/lib.rs:3 same as 9 (not found)\n\
             FIXED 4 src/lib.rs:3 abc1234\n\
             REJECTED 21 - Cleared on?[2J re?start.\n\
             FIXED 22 src/lib.rs abc1234\n\
             FIXED 23 src/lib.rs:3 -\n",
        );
}

#[test]
fn lists_entries_as_json() {
    let setup = Setup::new();
    fill(&setup.store());
    let output = setup
        .rlp(setup.dir.path())
        .args(["list", "octo/repo#7", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let lines: Vec<Entry> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[1].same_as.as_deref(), Some("1"));
}

#[test]
fn lists_nothing_for_an_unknown_pull_request() {
    let setup = Setup::new();
    setup
        .rlp(setup.dir.path())
        .args(["list", "octo/repo#8"])
        .assert()
        .success()
        .stdout("");
}

#[test]
fn reports_errors() {
    let setup = Setup::new();
    let repo = setup.dir.path().join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join(".github")).unwrap();
    fs::write(
        repo.join(".github/review-loop.toml"),
        "llm.template = \"command\"\n",
    )
    .unwrap();
    setup
        .rlp(&repo)
        .args(["list", "octo/repo#7"])
        .assert()
        .code(2)
        .stderr(contains("rlp: ").and(contains("`llm` can't be set in a repository")));

    Command::cargo_bin("rlp")
        .unwrap()
        .env("HOME", setup.dir.path())
        .env("XDG_DATA_HOME", setup.dir.path().join("data"))
        .args([
            "list",
            "octo/repo#7",
            "--config",
            "/nonexistent/config.toml",
        ])
        .assert()
        .code(2)
        .stderr(contains("can't read /nonexistent/config.toml"));

    setup
        .rlp(setup.dir.path())
        .args(["list", "octo/repo"])
        .assert()
        .code(2)
        .stderr(contains("expected owner/repo#123"));
}
