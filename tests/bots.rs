//! `rlp bots`: listing the bots and switching them on and off.

mod common;

use std::fs;
use std::path::PathBuf;

use common::Setup;
use serde_json::{Value, json};

/// A configuration with four bots: codex and sourcery, gemini configured as
/// required, and mute, which rlp can't ask.
fn setup() -> Setup {
    let setup = Setup::new("http://127.0.0.1:9");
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
    let setup = setup();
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
