//! `rlp overview`: what it tells a window, with fakes of rlp and gh.
#![cfg(unix)]

mod common;

use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser;
use common::Setup;
use review_loop::cli::overview::serve;
use review_loop::cli::{Cli, Env, OverviewArgs};
use review_loop::overview::{Options, Output, Tools, run};
use review_loop::store::{Session, Store};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncWriteExt, BufReader, DuplexStream, duplex};
use tokio::task::{LocalSet, spawn_local};

const PR: &str = "me/app#7";

/// What the fake rlp answers, and how it was called.
struct Fake {
    ready: Value,
    report: Value,
    bots: Value,
    /// Whether it refuses to switch a bot.
    refuses: bool,
    /// How long a command takes, in ms.
    takes: u64,
    log: Vec<String>,
}

impl Fake {
    fn answer(&mut self, args: &[String]) -> Output {
        self.log.push(args.join(" "));
        let value = match args[1].as_str() {
            "ready" => &self.ready,
            "report" => &self.report,
            _ if args[0] == "--json" => &self.bots,
            _ if self.refuses => {
                return Output {
                    code: Some(2),
                    stderr: "rlp: no write access".into(),
                    ..Output::default()
                };
            }
            _ => &Value::Null,
        };
        Output {
            code: Some(0),
            stdout: value.to_string(),
            ..Output::default()
        }
    }
}

/// A checkout of the branch of the pull request, in a folder of its own.
struct Home {
    dir: TempDir,
    app: PathBuf,
    fake: Rc<RefCell<Fake>>,
}

fn git(app: &Path, args: &[&str]) {
    let options = [
        "user.name=a",
        "user.email=a@b",
        "commit.gpgsign=false",
        "core.hooksPath=/dev/null",
    ];
    let mut command = Command::new("git");
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        command.env_remove(var);
    }
    let options = options.iter().flat_map(|option| ["-c", option]);
    let done = command.arg("-C").arg(app).args(options).args(args).status();
    assert!(done.unwrap().success());
}

/// The `PATH` with the programs of `bin` first.
fn path(bin: &Path) -> std::ffi::OsString {
    let others = std::env::var_os("PATH").unwrap();
    let all = std::iter::once(bin.to_owned()).chain(std::env::split_paths(&others));
    std::env::join_paths(all).unwrap()
}

fn checkout(app: &Path, remote: &str) {
    fs::create_dir_all(app).unwrap();
    git(app, &["init", "-q", "-b", "topic"]);
    git(app, &["remote", "add", "origin", remote]);
    fs::write(app.join("a.rs"), "x\n").unwrap();
    git(app, &["add", "."]);
    git(app, &["commit", "-q", "-m", "x"]);
}

/// A `gh` that lists `pulls`.
fn gh(bin: &Path, pulls: &Value) {
    fs::create_dir_all(bin).unwrap();
    let file = bin.join("gh");
    fs::write(&file, format!("#!/bin/sh\ncat <<'END'\n{pulls}\nEND\n")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

fn pulls() -> Value {
    json!([{ "number": 7, "title": "Topic", "headRefName": "topic", "headRefOid": "x", "headRepositoryOwner": { "login": "Me" } }])
}

impl Home {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let app = fs::canonicalize(dir.path()).unwrap().join("app");
        checkout(&app, "https://github.com/me/app.git");
        gh(&dir.path().join("bin"), &pulls());
        let session = Session {
            agent: "codex".into(),
            id: "thread-12345".into(),
        };
        let store = Store::new(dir.path().join("store"));
        store
            .note_use(&PR.parse().unwrap(), &app, Some(&session))
            .unwrap();
        let review = json!({ "state": "findings", "rounds": { "findings": 1 }, "findings": { "total": 1, "open": 1 } });
        let fake = Fake {
            ready: json!({
                "title": "Topic",
                "checks": [{ "name": "lint", "state": "failure", "url": "https://ci" }],
                "bots": [{ "bot": "codex", "state": "findings" }],
            }),
            report: json!({ "open": [
                { "id": "1", "bot": "codex", "path": "a.rs", "line": 3, "url": "https://finding", "finding": "**Broken**" },
                { "id": "2", "path": "../a.rs", "url": "http://plain", "finding": "x" },
            ] }),
            bots: json!({ "source": "user", "bots": [{ "bot": "codex", "active": "on", "review": review }, { "bot": "gemini", "active": "off" }] }),
            refuses: false,
            takes: 5,
            log: vec![],
        };
        Self {
            app,
            dir,
            fake: Rc::new(RefCell::new(fake)),
        }
    }

    /// Starts the overview of the window with the folder `app`, in sight.
    async fn start(&self) -> Host {
        let fake = self.fake.clone();
        let options = Options {
            tools: Tools {
                path: path(&self.dir.path().join("bin")),
                store: Store::new(self.dir.path().join("store")),
                claude: Some(self.dir.path().join("claude")),
                rlp: Rc::new(move |args, _| {
                    let got = fake.borrow_mut().answer(&args);
                    let takes = Duration::from_millis(fake.borrow().takes);
                    Box::pin(async move {
                        tokio::time::sleep(takes).await;
                        got
                    })
                }),
            },
            cache: self.dir.path().join("cache"),
            memory: Some(self.dir.path().join("memory.json")),
        };
        let mut host = Host::new(|input, mut out| async move {
            run(options, BufReader::new(input), &mut out).await
        });
        host.say(&self.window("manual")).await;
        host.say(&json!({ "do": "look", "looking": true })).await;
        host
    }

    fn window(&self, keep: &str) -> Value {
        json!({ "do": "window", "folders": [self.app], "keep_merged": keep, "version": "0.0.1", "pid": std::process::id() })
    }

    /// The commands of rlp that switched bots.
    fn switches(&self) -> Vec<String> {
        let fake = self.fake.borrow();
        let all = fake.log.iter().filter(|l| l.starts_with("bots "));
        all.cloned().collect()
    }
}

/// What the overview wrote.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Write for Out {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The window that runs the overview.
struct Host {
    input: DuplexStream,
    out: Out,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Host {
    fn new<F>(start: impl FnOnce(DuplexStream, Out) -> F) -> Self
    where
        F: Future<Output = anyhow::Result<()>> + 'static,
    {
        let (input, other) = duplex(64 * 1024);
        let out = Out::default();
        let task = spawn_local(start(other, out.clone()));
        Self { input, out, task }
    }

    async fn say(&mut self, message: &Value) {
        let line = format!("{message}\n");
        self.input.write_all(line.as_bytes()).await.unwrap();
    }

    /// What it was told so far under `key`.
    fn told(&self, key: &str) -> Vec<Value> {
        let text = String::from_utf8(self.out.0.lock().unwrap().clone()).unwrap();
        let lines = text
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap());
        lines
            .filter_map(|mut l| l.get_mut(key).map(Value::take))
            .collect()
    }

    fn state(&self) -> Value {
        self.told("state").pop().unwrap_or_default()
    }

    /// Waits until the state is as wanted.
    async fn until(&self, what: &str, is_so: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..1_000 {
            let state = self.state();
            if is_so(&state) {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never: {what}: {}", self.state());
    }

    /// Waits until a switch of `bot` started and ended.
    async fn switched(&self, pr: &Value, bot: &str) {
        let busy = json!({ "pr": pr, "bot": bot });
        self.until("the switch", |s| {
            s["busy"].is_null() && self.told("state").iter().any(|s| s["busy"] == busy)
        })
        .await;
    }

    /// Waits for the `n`th thing told under `key`.
    async fn nth(&self, key: &str, n: usize) -> Value {
        self.until(key, |_| self.told(key).len() > n).await;
        self.told(key).swap_remove(n)
    }

    /// Ends the input, which ends the overview.
    async fn stop(self) {
        drop(self.input);
        self.task.await.unwrap().unwrap();
    }
}

fn len(value: &Value) -> usize {
    value.as_array().map_or(0, Vec::len)
}

#[tokio::test]
async fn shows_a_pull_request_and_opens_what_it_names() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            let mut host = home.start().await;
            let state = host
                .until("details and the worktree", |s| {
                    len(&s["details"]["bots"]["rows"]) == 1 && len(&s["cards"][0]["trees"]) == 1
                })
                .await;
            let card = &state["cards"][0];
            assert_eq!(
                (&card["name"], &card["state"]),
                (&json!("#7"), &json!("failed"))
            );
            assert_eq!(
                (&state["selected"], &state["tab"]),
                (&json!(PR), &json!("checks"))
            );
            assert_eq!(card["sessions"][0]["text"], "codex thread-1");
            assert_eq!(state["details"]["findings"]["rows"][0]["text"], "Broken");
            assert_eq!(state["totals"]["failed"], 1);
            assert_eq!(state["versions"]["differ"], true);
            // The page gets no session ID to act on.
            assert!(!state.to_string().contains("thread-12345"));

            for (button, i) in [
                ("finding", 0),
                ("check", 0),
                ("page", 0),
                ("pr", 0),
                ("session", 0),
                ("tree", 0),
            ] {
                host.say(&json!({ "do": button, "pr": PR, "i": i })).await;
            }
            host.nth("open", 5).await;
            let opened = host.told("open");
            assert_eq!(
                opened[0],
                json!({ "what": "file", "path": home.app.join("a.rs"), "line": 3 })
            );
            let urls: Vec<_> = opened[1..4]
                .iter()
                .map(|o| o["url"].as_str().unwrap())
                .collect();
            assert_eq!(
                urls,
                [
                    "https://ci",
                    "https://finding",
                    "https://github.com/me/app/pull/7"
                ]
            );
            assert_eq!(
                (&opened[4]["id"], &opened[4]["place"]),
                (&json!("thread-12345"), &json!("codex"))
            );
            assert_eq!(opened[5], json!({ "what": "tree", "path": home.app }));

            // What it does not know does nothing, nor does a path out of the
            // worktree or a link that is no web page.
            for (button, pr, i) in [
                ("nonsense", PR, 0),
                ("pr", "x/y#1", 0),
                ("session", PR, 9),
                ("finding", PR, 9),
                ("finding", PR, 1),
                ("page", PR, 1),
                ("remove", PR, 0),
            ] {
                host.say(&json!({ "do": button, "pr": pr, "i": i })).await;
            }
            for message in [
                json!({ "do": "nonsense" }),
                json!({ "do": "tab" }),
                json!({ "do": "switch", "bot": "codex" }),
                json!({ "do": "reset", "pr": PR }),
                json!({ "do": "select", "pr": PR }),
                json!({ "do": "select", "pr": PR }),
            ] {
                host.say(&message).await;
            }
            host.input.write_all(b"{\n").await.unwrap();
            host.until("the complaint", |_| {
                host.told("log")
                    .iter()
                    .any(|l| l.as_str().unwrap().starts_with("can't read a message"))
            })
            .await;
            assert_eq!(host.told("open").len(), 6);
            assert_eq!(len(&host.state()["cards"]), 1);

            // With several repositories, the number alone names none.
            let other = home.dir.path().join("other");
            checkout(&other, "https://github.com/me/other.git");
            let window = json!({ "do": "window", "folders": [home.app, other] });
            host.say(&window).await;
            host.until("the full name", |s| s["cards"][0]["name"] == PR)
                .await;
            host.stop().await;
        })
        .await;
}

#[tokio::test]
async fn switches_bots_and_recalls_all_after_a_restart() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            let mut host = home.start().await;
            host.until("the bots", |s| len(&s["details"]["bots"]["rows"]) == 1)
                .await;
            host.say(&json!({ "do": "tab", "tab": "bots" })).await;
            host.until("the tab", |s| s["tab"] == "bots").await;
            let switch = |bot| json!({ "do": "switch", "pr": PR, "bot": bot });
            host.say(&switch("gemini")).await;
            // One at a time.
            host.say(&switch("codex")).await;
            host.say(&switch("nobody")).await;
            host.switched(&json!(PR), "gemini").await;
            home.fake.borrow_mut().refuses = true;
            host.say(&switch("codex")).await;
            host.until("the refusal", |s| s["failed"] == "rlp: no write access")
                .await;
            assert_eq!(
                home.switches(),
                [
                    format!("bots on gemini --pr {PR}"),
                    format!("bots off codex --pr {PR}")
                ]
            );
            host.say(&json!({ "do": "select", "pr": PR })).await;
            host.until("no failure", |s| s["failed"].is_null()).await;

            // The choice of the checkout counts for all its pull requests.
            home.fake.borrow_mut().refuses = false;
            home.fake.borrow_mut().bots["source"] = json!("local");
            host.say(&json!({ "do": "refresh" })).await;
            host.until("the choice", |s| s["details"]["bots"]["local"] == true)
                .await;
            host.say(&json!({ "do": "reset", "pr": PR })).await;
            host.until("the reset", |_| home.switches().len() == 3)
                .await;
            assert_eq!(home.switches()[2], "bots reset --local");
            host.until("its end", |s| s["busy"].is_null()).await;
            host.stop().await;

            // All of it shows before rlp answers, in the tab chosen.
            home.fake.borrow_mut().takes = 500;
            let again = home.start().await;
            again.until("the card", |s| len(&s["cards"]) == 1).await;
            let mut states = again.told("state").into_iter();
            let first = states.find(|s| len(&s["cards"]) == 1).unwrap();
            assert_eq!(
                (&first["tab"], &first["cards"][0]["old"]),
                (&json!("bots"), &json!(true))
            );
            assert_eq!(len(&first["details"]["findings"]["rows"]), 2);
            again
                .until("the news", |s| s["cards"][0]["old"] == false)
                .await;
            again.stop().await;
        })
        .await;
}

#[tokio::test]
async fn a_switch_ends_although_the_window_lost_the_pull_request() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            let mut host = home.start().await;
            host.until("the bots", |s| len(&s["details"]["bots"]["rows"]) == 1)
                .await;
            home.fake.borrow_mut().takes = 1_000;
            host.say(&json!({ "do": "switch", "pr": PR, "bot": "gemini" }))
                .await;
            host.until("the switch", |s| !s["busy"].is_null()).await;
            host.say(&json!({ "do": "window", "folders": [home.dir.path()] }))
                .await;
            host.until("no card", |s| len(&s["cards"]) == 0 && !s["busy"].is_null())
                .await;
            host.switched(&json!(PR), "gemini").await;
            assert_eq!(host.state()["failed"], Value::Null);
            host.stop().await;
        })
        .await;
}

#[tokio::test]
async fn a_merged_pull_request_stays_until_it_is_removed_or_as_long_as_set() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            home.fake.borrow_mut().ready = json!({ "title": "T", "closed": true, "merged": true });
            let mut host = home.start().await;
            host.until("the merge", |s| s["cards"][0]["state"] == "merged")
                .await;
            host.say(&json!({ "do": "remove", "pr": PR })).await;
            host.until("its end", |s| len(&s["cards"]) == 0).await;

            // Someone who asks for it gets it back.
            host.say(&json!({ "do": "find", "pr": "Me/App#7" })).await;
            assert_eq!(
                host.nth("found", 0).await,
                json!({ "pr": "Me/App#7", "name": PR })
            );
            host.say(&json!({ "do": "show", "pr": PR })).await;
            host.until("the card", |s| len(&s["cards"]) == 1).await;

            host.say(&home.window("0")).await;
            host.until("none", |s| len(&s["cards"]) == 0).await;
            host.say(&json!({ "do": "find", "pr": PR })).await;
            assert_eq!(host.nth("found", 1).await["name"], Value::Null);
            // One it does not know may just have been named, so it looks.
            for pr in ["me/other#1", "me/other#2"] {
                host.say(&json!({ "do": "find", "pr": pr })).await;
            }
            assert_eq!(host.nth("found", 3).await["name"], Value::Null);
            host.stop().await;
        })
        .await;
}

#[tokio::test]
async fn without_a_pull_request_switches_the_bots_of_the_checkout() {
    LocalSet::new().run_until(async {
        let home = Home::new();
        gh(&home.dir.path().join("bin"), &json!([]));
        fs::remove_dir_all(home.dir.path().join("store")).unwrap();
        home.fake.borrow_mut().bots = json!({ "source": "local", "bots": [{ "bot": "codex", "active": "on" }, { "bot": "gemini", "active": "off" }] });
        let mut host = home.start().await;
        let state = host.until("the bots", |s| !s["plain"].is_null()).await;
        assert_eq!((&state["selected"], &state["details"], &state["found"]), (&Value::Null, &Value::Null, &json!(true)));
        host.say(&json!({ "do": "switch", "pr": null, "bot": "--evil" })).await;
        host.say(&json!({ "do": "switch", "pr": null, "bot": "gemini" })).await;
        host.switched(&Value::Null, "gemini").await;
        host.say(&json!({ "do": "reset", "pr": null })).await;
        host.until("the reset", |_| home.switches().len() == 2).await;
        assert_eq!(home.switches(), ["bots on --local gemini", "bots reset --local"]);

            // Once its folder is gone, no other checkout is changed.
            host.until("the bots again", |s| s["busy"].is_null() && !s["plain"].is_null())
                .await;
            let (app, away) = (&home.app, home.dir.path().join("away"));
            fs::rename(app, &away).unwrap();
            host.say(&json!({ "do": "reset", "pr": null })).await;
            host.until("the failure", |s| s["failed"] == "rlp: the folder is gone")
                .await;
            assert_eq!(home.switches().len(), 2);
            fs::rename(&away, app).unwrap();

        // Several repositories may each have their own.
        let other = home.dir.path().join("other");
        checkout(&other, "https://github.com/me/other.git");
        host.until("its end", |s| s["busy"].is_null()).await;
        host.say(&json!({ "do": "window", "folders": [home.app, other, home.dir.path()] })).await;
        host.until("none", |s| s["plain"].is_null()).await;
        host.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_window_without_a_repository_says_so() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            let mut host = home.start().await;
            host.say(&json!({ "do": "look", "looking": false })).await;
            let window = json!({ "do": "window", "folders": [home.dir.path()] });
            host.say(&window).await;
            let state = host
                .until("none", |s| s["found"] == true && len(&s["cards"]) == 0)
                .await;
            assert_eq!(state["plain"], Value::Null);
            host.stop().await;
        })
        .await;
}

#[tokio::test]
async fn the_sample_data_acts_on_itself_alone() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            let mut host = home.start().await;
            host.until("the card", |s| len(&s["cards"]) == 1).await;
            host.say(&json!({ "do": "sample" })).await;
            let state = host.until("the sample", |s| len(&s["cards"]) == 12).await;
            let cards = state["cards"].as_array().unwrap();
            let states: std::collections::BTreeSet<_> =
                cards.iter().map(|c| c["state"].as_str().unwrap()).collect();
            assert_eq!(states.len(), 7);
            let first = &state["selected"];
            host.say(&json!({ "do": "switch", "pr": first, "bot": "gemini" }))
                .await;
            host.until("the switch", |s| {
                let rows = s["details"]["bots"]["rows"].as_array().unwrap();
                rows.iter().any(|b| b["who"] == "gemini")
            })
            .await;
            host.say(&json!({ "do": "reset", "pr": first })).await;
            host.until("the reset", |s| s["details"]["bots"]["local"] == false)
                .await;
            host.say(&json!({ "do": "pr", "pr": first })).await;
            assert_eq!(host.nth("open", 0).await, json!({ "what": "sample" }));
            // What comes meanwhile does not disturb it.
            host.say(&home.window("manual")).await;
            host.say(&json!({ "do": "look", "looking": true })).await;
            host.say(&json!({ "do": "switch", "bot": "codex" })).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(host.state()["sample"], true);
            host.say(&json!({ "do": "refresh" })).await;
            host.say(&json!({ "do": "remove", "pr": cards.last().unwrap()["pr"] }))
                .await;
            host.until("one less", |s| len(&s["cards"]) == 11).await;
            host.say(&json!({ "do": "sample" })).await;
            host.until("the real one", |s| {
                s["sample"] == false && len(&s["cards"]) == 1
            })
            .await;
            assert_eq!(home.switches(), [] as [String; 0]);
            host.stop().await;
        })
        .await;
}

#[tokio::test]
async fn reads_again_what_a_command_changed() {
    LocalSet::new()
        .run_until(async {
            let home = Home::new();
            let stamp = home.dir.path().join("stamp");
            fs::write(&stamp, "").unwrap();
            home.fake.borrow_mut().ready["stamp"] = json!(stamp);
            let mut host = home.start().await;
            host.until("the details", |s| len(&s["details"]["bots"]["rows"]) == 1)
                .await;
            home.fake.borrow_mut().ready["title"] = json!("New");
            fs::remove_file(&stamp).unwrap();
            host.until("the title", |s| s["cards"][0]["title"] == "New")
                .await;
            // A page that was opened gets the state, although nothing changed.
            let before = host.told("state").len();
            host.say(&json!({ "do": "hello" })).await;
            host.nth("state", before).await;
            host.stop().await;
        })
        .await;
}

#[tokio::test]
async fn runs_the_commands_in_the_process() {
    LocalSet::new()
        .run_until(async {
            // No GitHub answers; a repository of this name is none of GitHub.
            for (remote, error) in [("me/app", "rlp: "), ("me/a~b", "rlp: error: invalid value")] {
                let setup = Setup::new("http://127.0.0.1:1");
                let app = setup.dir.path().join("app");
                checkout(&app, &format!("https://github.com/{remote}.git"));
                gh(&setup.dir.path().join("bin"), &pulls());
                let env = Env {
                    path: path(&setup.dir.path().join("bin")),
                    ..setup.env()
                };
                let config = setup.dir.path().join("config.toml");
                let store = setup.store();
                let mut host = Host::new(|input, mut out| async move {
                    let cli = Cli::parse_from(["rlp", "--config", config.to_str().unwrap()]);
                    let args = OverviewArgs {
                        memory: None,
                        cmux: None,
                    };
                    serve(&args, (&cli, &env), &store, BufReader::new(input), &mut out).await
                });
                host.say(&json!({ "do": "window", "folders": [app] })).await;
                let state = host
                    .until("the failure", |s| s["cards"][0]["state"] == "unknown")
                    .await;
                let told = state["cards"][0]["error"].as_str().unwrap();
                assert!(told.starts_with(error), "{told}");
                // The bots come from the configuration alone.
                gh(&setup.dir.path().join("bin"), &json!([]));
                host.say(&json!({ "do": "refresh" })).await;
                host.until("the bots", |s| !s["plain"].is_null()).await;
                host.stop().await;
            }
        })
        .await;
}

#[test]
fn ends_with_its_input() {
    let setup = Setup::new("http://127.0.0.1:1");
    let config = setup.dir.path().join("config.toml");
    assert_cmd::Command::cargo_bin("rlp")
        .unwrap()
        .arg("--config")
        .arg(config)
        .arg("overview")
        .write_stdin("{\"do\":\"hello\"}\n")
        .assert()
        .success()
        .stdout(predicates::str::starts_with("{\"state\":"));
}
