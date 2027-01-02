//! `plugin`: install and update the plugins for Claude Code and Codex, with
//! fakes of their CLIs that log how they are called.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use clap::Parser;
use common::Setup;
use review_loop::cli::{self, Cli, Env};
use review_loop::plugin::{self, VERSION};

const ID: &str = "review-loop@review-loop";

/// A fake CLI of an agent.
struct Fake<'a> {
    /// What `plugin list --json` prints, for Codex `plugin list -m
    /// review-loop --json`.
    list: &'a str,
    /// What `plugin marketplace list --json` prints.
    marketplaces: &'a str,
    /// The arguments it fails on, as a `case` pattern.
    fail: &'a str,
}

impl Default for Fake<'_> {
    fn default() -> Self {
        Self {
            list: "[]",
            marketplaces: r#"{"marketplaces":[]}"#,
            fail: "never",
        }
    }
}

fn bin(setup: &Setup) -> PathBuf {
    setup.dir.path().join("bin")
}

fn log(setup: &Setup) -> String {
    fs::read_to_string(setup.dir.path().join("log")).unwrap_or_default()
}

fn plugin_dir(setup: &Setup) -> PathBuf {
    setup.dir.path().join("data").join("plugin")
}

/// Puts a fake `name` on the PATH of `setup`.
fn fake(setup: &Setup, name: &str, fake: &Fake) {
    let bin = bin(setup);
    fs::create_dir_all(&bin).unwrap();
    let log = setup.dir.path().join("log");
    let list_args = if name == "codex" {
        "plugin list -m review-loop --json"
    } else {
        "plugin list --json"
    };
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"{name} $*\" >> '{log}'\ncase \"$*\" in\n\
         {fail}) echo 'it broke' >&2; exit 1 ;;\n\
         '{list_args}') printf '%s' '{list}' ;;\n\
         'plugin marketplace list --json') printf '%s' '{marketplaces}' ;;\nesac\n",
        log = log.display(),
        fail = fake.fail,
        list = fake.list,
        marketplaces = fake.marketplaces,
    );
    let file = bin.join(name);
    fs::write(&file, script).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn update_without_any_agent_says_how_to_install() {
    let setup = Setup::new("http://127.0.0.1:9");
    let out = setup.run(&["plugin", "update"]).await.unwrap();
    assert!(out.contains("rlp plugin install claude"), "{out}");
    assert!(!plugin_dir(&setup).exists());

    // With the CLIs but without the plugin, too.
    fake(&setup, "claude", &Fake::default());
    fake(
        &setup,
        "codex",
        &Fake {
            list: r#"{"installed":[]}"#,
            ..Fake::default()
        },
    );
    let out = setup.run(&["plugin", "update"]).await.unwrap();
    assert!(out.starts_with("No agent has the plugin"), "{out}");
    let out = setup.run(&["--json", "plugin", "update"]).await.unwrap();
    let out: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["action"], "NONE");
    assert!(out["message"].as_str().unwrap().starts_with("No agent"));
}

#[tokio::test]
async fn installs_for_claude_from_its_own_folder() {
    let setup = Setup::new("http://127.0.0.1:9");
    fake(&setup, "claude", &Fake::default());
    let out = setup.run(&["plugin", "install", "claude"]).await.unwrap();
    assert_eq!(
        out,
        format!(
            "INSTALLED claude {VERSION}\nRestart the sessions of the agent to load the plugin.\n"
        )
    );
    let dir = plugin_dir(&setup);
    assert_eq!(
        log(&setup),
        format!(
            "claude plugin marketplace add {}\nclaude plugin install {ID} --json\n\
             claude plugin update {ID} --json\n",
            dir.display()
        )
    );
    for (path, content) in plugin::FILES {
        assert_eq!(
            &fs::read_to_string(dir.join(path)).unwrap(),
            content,
            "{path}"
        );
    }
    assert_eq!(
        fs::read_to_string(dir.join(".rlp-version")).unwrap(),
        format!("{VERSION}\n")
    );

    // Again: the folder is written anew, without what was left in it.
    fs::write(dir.join("stale"), "").unwrap();
    setup.run(&["plugin", "install", "claude"]).await.unwrap();
    assert!(!dir.join("stale").exists());
}

#[tokio::test]
async fn installs_for_codex_and_replaces_another_marketplace() {
    let setup = Setup::new("http://127.0.0.1:9");
    let github = r#"{"marketplaces":[{"name":"review-loop","marketplaceSource":{"sourceType":"git","source":"https://github.com/udondan/review-loop.git"}}]}"#;
    fake(
        &setup,
        "codex",
        &Fake {
            marketplaces: github,
            ..Fake::default()
        },
    );
    let out = setup
        .run(&["--json", "plugin", "install", "codex"])
        .await
        .unwrap();
    assert_eq!(
        out,
        format!("{{\"action\":\"INSTALLED\",\"agent\":\"codex\",\"version\":\"{VERSION}\"}}\n")
    );
    let dir = plugin_dir(&setup);
    assert_eq!(
        log(&setup),
        format!(
            "codex plugin marketplace list --json\ncodex plugin marketplace remove review-loop\n\
             codex plugin marketplace add {}\ncodex plugin add {ID}\n",
            dir.display()
        )
    );
}

#[tokio::test]
async fn keeps_the_marketplace_of_codex_that_is_the_folder() {
    let setup = Setup::new("http://127.0.0.1:9");
    let dir = plugin_dir(&setup);
    let own = format!(
        r#"{{"marketplaces":[{{"name":"review-loop","marketplaceSource":{{"sourceType":"local","source":"{}"}}}},{{"name":"other"}}]}}"#,
        dir.display()
    );
    fake(
        &setup,
        "codex",
        &Fake {
            marketplaces: &own,
            ..Fake::default()
        },
    );
    setup.run(&["plugin", "install", "codex"]).await.unwrap();
    assert!(!log(&setup).contains("remove"), "{}", log(&setup));
}

#[tokio::test]
async fn updates_every_agent_that_has_the_plugin() {
    let setup = Setup::new("http://127.0.0.1:9");
    let claude = format!(r#"[{{"id":"other@x"}},{{"id":"{ID}"}}]"#);
    fake(
        &setup,
        "claude",
        &Fake {
            list: &claude,
            ..Fake::default()
        },
    );
    let codex = format!(r#"{{"installed":[{{"pluginId":"{ID}"}}]}}"#);
    fake(
        &setup,
        "codex",
        &Fake {
            list: &codex,
            ..Fake::default()
        },
    );
    let out = setup.run(&["plugin", "update"]).await.unwrap();
    assert_eq!(
        out,
        format!(
            "UPDATED claude {VERSION}\nUPDATED codex {VERSION}\n\
             Restart the sessions of the agent to load the plugin.\n"
        )
    );
    // An update doesn't install for Claude: the plugin may live in another scope.
    let log = log(&setup);
    assert!(!log.contains("plugin install"), "{log}");
    assert!(
        log.contains(&format!("claude plugin update {ID} --json")),
        "{log}"
    );
    assert!(log.contains(&format!("codex plugin add {ID}")), "{log}");
}

#[tokio::test]
async fn reports_what_a_cli_says_when_it_fails() {
    let setup = Setup::new("http://127.0.0.1:9");
    fake(
        &setup,
        "claude",
        &Fake {
            fail: "'plugin install'*",
            ..Fake::default()
        },
    );
    let err = setup
        .run(&["plugin", "install", "claude"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "claude failed: it broke");

    // Without output.
    let script = bin(&setup).join("claude");
    fs::write(&script, "#!/bin/sh\nexit 3\n").unwrap();
    let err = setup.run(&["plugin", "update"]).await.unwrap_err();
    assert_eq!(err.to_string(), "claude failed: no output");

    // That can't be started.
    fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();
    let err = setup.run(&["plugin", "update"]).await.unwrap_err();
    assert!(err.to_string().starts_with("can't run claude"), "{err:#}");

    // That prints no JSON.
    fs::write(&script, "#!/bin/sh\necho nope\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let err = setup.run(&["plugin", "update"]).await.unwrap_err();
    assert_eq!(err.to_string(), "can't read the plugins of claude");
}

#[tokio::test]
async fn gives_up_on_a_cli_that_does_not_answer() {
    let setup = Setup::new("http://127.0.0.1:9");
    fake(&setup, "claude", &Fake::default());
    // Such as `codex plugin list` while a remote marketplace doesn't answer.
    let script = bin(&setup).join("codex");
    fs::write(&script, "#!/bin/sh\nexec /bin/sleep 60\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = setup.env();
    // Long enough for the fake `claude`, which must answer, on a busy machine.
    env.agent_timeout = std::time::Duration::from_secs(2);
    let cli = Cli::try_parse_from(["rlp", "plugin", "update"]).unwrap();
    let mut out = Vec::new();
    let started = std::time::Instant::now();
    let err = cli::execute(&cli, &env, &mut out).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "`codex plugin list -m review-loop --json` didn't answer within 2s"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[tokio::test]
async fn needs_the_cli_of_the_agent() {
    let setup = Setup::new("http://127.0.0.1:9");
    let err = setup
        .run(&["plugin", "install", "claude"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "can't find `claude` on the PATH");
    let err = setup
        .run(&["plugin", "install", "codex"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "can't find `codex` on the PATH");

    fake(
        &setup,
        "codex",
        &Fake {
            marketplaces: "nope",
            ..Fake::default()
        },
    );
    let err = setup
        .run(&["plugin", "install", "codex"])
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "can't read the marketplaces of codex");
}

#[tokio::test]
async fn needs_a_folder_it_can_write() {
    let setup = Setup::new("http://127.0.0.1:9");
    fake(&setup, "claude", &Fake::default());
    // The data directory is a file.
    fs::write(setup.dir.path().join("data"), "").unwrap();
    let err = setup
        .run(&["plugin", "install", "claude"])
        .await
        .unwrap_err();
    assert!(err.to_string().starts_with("can't create "), "{err:#}");

    let mut env = setup.env();
    env.data_dir = None;
    let cli = Cli::try_parse_from(["rlp", "plugin", "install", "claude"]).unwrap();
    let err = cli::execute(&cli, &env, &mut Vec::new()).await.unwrap_err();
    assert_eq!(err.to_string(), "can't find the home directory");
}

/// Writes the folder as an older rlp would have.
fn written_by(setup: &Setup, version: &str) {
    let dir = plugin_dir(setup);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".rlp-version"), format!("{version}\n")).unwrap();
}

#[tokio::test]
async fn a_newer_rlp_updates_the_plugin_by_itself() {
    let setup = Setup::new("http://127.0.0.1:9");
    let env = setup.env();
    let claude = format!(r#"[{{"id":"{ID}"}}]"#);
    fake(
        &setup,
        "claude",
        &Fake {
            list: &claude,
            ..Fake::default()
        },
    );

    // Without the folder, no plugin came from rlp.
    assert_eq!(plugin::heal(&env).await, None);
    // The same version.
    written_by(&setup, VERSION);
    assert_eq!(plugin::heal(&env).await, None);
    // A newer one, from another rlp on the PATH.
    written_by(&setup, "999.0.0");
    assert_eq!(plugin::heal(&env).await, None);
    assert_eq!(log(&setup), "");

    // An older one, while another rlp updates it.
    written_by(&setup, "0.0.1");
    let lock = setup.dir.path().join("data").join("plugin.lock");
    fs::write(&lock, "").unwrap();
    assert_eq!(plugin::heal(&env).await, None);
    fs::remove_file(&lock).unwrap();

    let news = plugin::heal(&env).await.unwrap();
    assert_eq!(
        news,
        format!(
            "updated the plugin to {VERSION} for claude; restart their sessions or reload their windows to load it"
        )
    );
    assert!(!lock.exists());
    assert_eq!(
        fs::read_to_string(plugin_dir(&setup).join(".rlp-version")).unwrap(),
        format!("{VERSION}\n")
    );

    // Through the command line, not for `rlp plugin update` or without a command.
    written_by(&setup, "0.0.1");
    for args in [&["rlp"][..], &["rlp", "plugin", "update"]] {
        plugin::heal_before(&Cli::try_parse_from(args).unwrap(), &env).await;
        assert!(log(&setup).ends_with(&format!("claude plugin update {ID} --json\n")));
    }
    for args in [
        &["rlp", "list", "octo/repo#1"][..],
        &["rlp", "plugin", "install", "codex"],
    ] {
        written_by(&setup, "0.0.1");
        let before = log(&setup);
        plugin::heal_before(&Cli::try_parse_from(args).unwrap(), &env).await;
        assert!(log(&setup).len() > before.len());
    }

    // Nothing to do for the same version.
    written_by(&setup, VERSION);
    let before = log(&setup);
    let cli = Cli::try_parse_from(["rlp", "list", "octo/repo#1"]).unwrap();
    plugin::heal_before(&cli, &env).await;
    assert_eq!(log(&setup), before);

    // Not by a development build.
    written_by(&setup, "0.0.1");
    let env = Env { heal: false, ..env };
    plugin::heal_before(&cli, &env).await;
    assert_eq!(log(&setup), before);
}

#[tokio::test]
async fn tells_when_it_could_not_update_the_plugin() {
    let setup = Setup::new("http://127.0.0.1:9");
    let env = setup.env();
    // No agent has it: only the folder is written.
    written_by(&setup, "0.0.1");
    assert_eq!(
        plugin::heal(&env).await.unwrap(),
        format!("wrote the plugin {VERSION}")
    );

    written_by(&setup, "0.0.1");
    fake(
        &setup,
        "claude",
        &Fake {
            list: &format!(r#"[{{"id":"{ID}"}}]"#),
            fail: "'plugin update'*",
            ..Fake::default()
        },
    );
    assert_eq!(
        plugin::heal(&env).await.unwrap(),
        format!("can't update the plugin to {VERSION}: claude failed: it broke")
    );
    // The next run tries again.
    assert_eq!(
        plugin::heal(&env).await.unwrap(),
        format!("can't update the plugin to {VERSION}: claude failed: it broke")
    );

    let mut env = env;
    env.data_dir = None;
    assert_eq!(plugin::heal(&env).await, None);
}

/// A fake `code` that lists `extensions`, one a line, and fails on `fail`.
fn fake_code(setup: &Setup, extensions: &str, fail: &str) {
    let bin = bin(setup);
    fs::create_dir_all(&bin).unwrap();
    let log = setup.dir.path().join("log");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"code $*\" >> '{}'\ncase \"$*\" in\n\
         {fail}) echo 'it broke' >&2; exit 1 ;;\n\
         --list-extensions) printf '{extensions}' ;;\nesac\n",
        log.display(),
    );
    let file = bin.join("code");
    fs::write(&file, script).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn installs_the_extension_for_vs_code() {
    let setup = Setup::new("http://127.0.0.1:9");
    let err = setup.run(&["plugin", "install", "vscode"]).await;
    let err = err.unwrap_err().to_string();
    assert!(
        err.contains("can't find `code` on the PATH: in VS Code"),
        "{err}"
    );

    fake_code(&setup, "", "never");
    let out = setup.run(&["plugin", "install", "vscode"]).await.unwrap();
    assert_eq!(
        out,
        format!(
            "INSTALLED vscode {VERSION}\nReload the windows of VS Code to load the extension.\n"
        )
    );
    let package = plugin_dir(&setup).join("vscode.vsix");
    assert!(fs::read(&package).unwrap().starts_with(b"PK"));
    assert_eq!(
        log(&setup),
        format!("code --force --install-extension {}\n", package.display())
    );
}

#[tokio::test]
async fn updates_the_extension_only_where_it_is_installed() {
    let setup = Setup::new("http://127.0.0.1:9");
    fake_code(&setup, "other.review-loop\\n", "never");
    let out = setup.run(&["plugin", "update"]).await.unwrap();
    assert!(out.contains("rlp plugin install vscode"), "{out}");

    fake_code(&setup, "a.b\\nUdondan.review-loop\\n", "never");
    let out = setup.run(&["--json", "plugin", "update"]).await.unwrap();
    assert_eq!(
        out,
        format!("{{\"action\":\"UPDATED\",\"agent\":\"vscode\",\"version\":\"{VERSION}\"}}\n")
    );

    fake_code(&setup, "", "--force*");
    let err = setup.run(&["plugin", "install", "vscode"]).await;
    assert_eq!(err.unwrap_err().to_string(), "code failed: it broke");
}
