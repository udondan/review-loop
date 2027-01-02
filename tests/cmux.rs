//! The overview in cmux: its server and `rlp open`, with a fake of cmux.
#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use common::Setup;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use reqwest::{Client, StatusCode};
use review_loop::cmux::serve::serve;
use review_loop::overview::{Options, Output, Tools};
use review_loop::store::Session;
use serde_json::{Value, json};

const WINDOW: &str = "W-1";
const PR: &str = "me/app#7";

/// A folder with the fake programs and what they answer: cmux prints the
/// file of its first word, and fails where there is none.
struct Fake {
    setup: Setup,
    app: PathBuf,
}

const CMUX: &str = r#"#!/bin/sh
dir=$(dirname "$0")
echo "$*" >> "$dir/log"
[ "$1" = rpc ] && cat >> "$dir/page"
case $1 in identify|workspace|tree|new-surface|broken) cat "$dir/$1" ;; esac
"#;
const PS: &str = r#"#!/bin/sh
case $1 in eww) cat "$(dirname "$0")/env" ;; *) exec /bin/ps "$@" ;; esac
"#;
const OPEN: &str = "#!/bin/sh\necho \"browse $*\" >> \"$(dirname \"$0\")/log\"\n";

impl Fake {
    fn new() -> Self {
        let setup = Setup::new("http://127.0.0.1:1");
        let app = fs::canonicalize(setup.dir.path()).unwrap().join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("a.rs"), "x\n").unwrap();
        let fake = Self { setup, app };
        fs::create_dir(fake.bin()).unwrap();
        for (name, text) in [
            ("cmux", CMUX),
            ("ps", PS),
            ("open", OPEN),
            (
                "gh",
                "#!/bin/sh\necho '[{\"number\":7,\"title\":\"T\",\"headRefName\":\"topic\",\"headRefOid\":\"x\",\"headRepositoryOwner\":{\"login\":\"me\"}}]'\n",
            ),
        ] {
            fake.put(name, text);
            fs::set_permissions(fake.bin().join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fake.put(
            "identify",
            &json!({ "caller": { "window_id": WINDOW } }).to_string(),
        );
        fake.put("new-surface", r#"{ "dock_surface_id": "EMPTY" }"#);
        fake.put(
            "env",
            "claude CMUX_SURFACE_ID=T-1 X=1 CMUX_WORKSPACE_ID=S-1\n",
        );
        fake.put("log", "");
        fake.workspaces(&[("S-1", &fake.app)]);
        fake.tabs(&[]);
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(&fake.app)
                .args(args)
                .status();
            assert!(done.unwrap().success());
        };
        git(&["init", "-q", "-b", "topic"]);
        git(&["remote", "add", "origin", "https://github.com/me/app.git"]);
        let session = Session {
            agent: "codex".into(),
            id: "thread-1".into(),
        };
        let store = fake.setup.store();
        store
            .note_use(&PR.parse().unwrap(), &fake.app, Some(&session))
            .unwrap();
        fake
    }

    fn bin(&self) -> PathBuf {
        self.setup.dir.path().join("bin")
    }

    fn put(&self, name: &str, text: &str) {
        fs::write(self.bin().join(name), text).unwrap();
    }

    fn workspaces(&self, all: &[(&str, &Path)]) {
        let all: Vec<_> = all
            .iter()
            .map(|(id, at)| json!({ "id": id, "current_directory": at }))
            .collect();
        self.put("workspace", &json!({ "workspaces": all }).to_string());
    }

    /// The tabs of the window, each with its address.
    fn tabs(&self, tabs: &[(&str, &str)]) {
        let tabs: Vec<_> = tabs
            .iter()
            .map(|(id, url)| json!({ "id": id, "url": url }))
            .collect();
        self.put(
            "tree",
            &json!({ "windows": [{ "panes": [{ "surfaces": tabs }] }] }).to_string(),
        );
    }

    fn path(&self) -> std::ffi::OsString {
        let others = std::env::var_os("PATH").unwrap();
        let all = std::iter::once(self.bin()).chain(std::env::split_paths(&others));
        std::env::join_paths(all).unwrap()
    }

    /// How cmux and the browser were called, without the window.
    fn log(&self) -> Vec<String> {
        let log = fs::read_to_string(self.bin().join("log")).unwrap();
        log.lines()
            .map(|l| l.replace(&format!(" --window {WINDOW}"), ""))
            .collect()
    }

    /// The calls of it that don't only look.
    fn calls(&self) -> Vec<String> {
        let is_look = |l: &String| {
            ["identify", "workspace", "tree"]
                .iter()
                .any(|o| l.starts_with(o))
        };
        self.log().into_iter().filter(|l| !is_look(l)).collect()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.setup.dir.path().join("store/cmux").join(name)
    }

    /// The address of the page once its server runs.
    async fn address(&self) -> String {
        for _ in 0..500 {
            let read = |name| -> Option<Value> {
                serde_json::from_slice(&fs::read(self.file(name)).ok()?).ok()
            };
            if let (Some(server), Some(key)) = (read("W-1.server"), read("key")) {
                return format!(
                    "http://127.0.0.1:{}/{}/",
                    server["port"],
                    key.as_str().unwrap()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no server");
    }

    fn options(&self) -> Options {
        let ready = json!({ "title": "T", "checks": [{ "name": "c", "state": "failure", "url": "https://ci" }] });
        let report = json!({ "open": [{ "id": "1", "path": "a.rs", "line": 1 }] });
        Options {
            tools: Tools {
                path: self.path(),
                store: self.setup.store(),
                claude: Some(self.setup.dir.path().join("claude")),
                rlp: Rc::new(move |args, _| {
                    let stdout = match args[1].as_str() {
                        "ready" => ready.to_string(),
                        "report" => report.to_string(),
                        _ => json!({}).to_string(),
                    };
                    Box::pin(async {
                        Output {
                            code: Some(0),
                            stdout,
                            ..Output::default()
                        }
                    })
                }),
            },
            cache: self.setup.dir.path().join("cache"),
            memory: None,
        }
    }

    /// Runs `steps` while the server runs, which has to outlast them unless
    /// they wait for its end.
    async fn during(&self, steps: impl Future<Output = ()>) {
        let store = self.setup.store();
        let server = serve(WINDOW, self.options(), &store, Duration::from_millis(100));
        let (done, ()) = tokio::join!(server, steps);
        done.unwrap();
        assert!(!self.file("W-1.server").exists());
    }
}

/// Waits until `is_so`.
async fn until(what: &str, is_so: impl Fn() -> bool) {
    for _ in 0..1_000 {
        if is_so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

struct Page {
    client: Client,
    address: String,
    origin: String,
}

impl Page {
    fn new(address: &str) -> Self {
        let origin = address.split('/').take(3).collect::<Vec<_>>().join("/");
        Self {
            client: Client::builder().no_proxy().build().unwrap(),
            address: address.to_owned(),
            origin,
        }
    }

    async fn get(&self, name: &str) -> reqwest::Response {
        self.client
            .get(format!("{}{name}", self.address))
            .send()
            .await
            .unwrap()
    }

    async fn post(&self, name: &str, origin: &str, body: String) -> StatusCode {
        let post = self.client.post(format!("{}{name}", self.address));
        post.header("origin", origin)
            .body(body)
            .send()
            .await
            .unwrap()
            .status()
    }

    async fn ask(&self, name: &str, message: &Value) -> StatusCode {
        self.post(name, &self.origin, message.to_string()).await
    }

    /// Reads states until one is as wanted.
    async fn until(events: &mut reqwest::Response, is_so: impl Fn(&Value) -> bool) -> Value {
        let mut text = String::new();
        loop {
            let more = tokio::time::timeout(Duration::from_secs(10), events.chunk()).await;
            text += std::str::from_utf8(&more.expect("another state").unwrap().unwrap()).unwrap();
            while let Some((event, rest)) = text.split_once("\n\n") {
                let state: Value =
                    serde_json::from_str(event.strip_prefix("data: ").unwrap()).unwrap();
                text = rest.to_owned();
                if is_so(&state) {
                    return state;
                }
            }
        }
    }
}

#[tokio::test]
async fn serves_its_own_page_only() {
    let fake = Fake::new();
    fake.during(Box::pin(async {
        let page = Page::new(&fake.address().await);
        let index = page.get("").await;
        assert_eq!(index.headers()["x-frame-options"], "DENY");
        assert!(
            index.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .starts_with("default-src 'none'")
        );
        let text = index.text().await.unwrap();
        for name in text
            .split('"')
            .filter(|t| t.contains(".js") || t.contains(".css"))
        {
            assert_eq!(page.get(name).await.status(), StatusCode::OK, "{name}");
        }
        assert_eq!(
            page.get("icon.svg").await.headers()["content-type"],
            "image/svg+xml"
        );
        for name in ["extension.js", "..%2fextension.js", "gone"] {
            assert_eq!(
                page.get(name).await.status(),
                StatusCode::NOT_FOUND,
                "{name}"
            );
        }
        // Without the key, or under another name.
        for address in [
            page.origin.clone(),
            format!("{}/wrong/", page.origin),
            page.address.replace("127.0.0.1", "localhost"),
        ] {
            let got = page.client.get(&address).send().await;
            assert!(
                got.is_err() || got.unwrap().status() == StatusCode::NOT_FOUND,
                "{address}"
            );
        }
        let tab = json!({ "do": "tab", "tab": "bots" }).to_string();
        assert_eq!(
            page.post("act", "https://evil.example", tab.clone()).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            page.client
                .delete(&page.address)
                .header("origin", &page.origin)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            page.post("act", &page.origin, tab).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            page.post("act", &page.origin, "{".into()).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            page.post("act", &page.origin, " ".repeat(70_000)).await,
            StatusCode::BAD_REQUEST
        );
        // Only what its buttons ask for.
        assert_eq!(
            page.ask("act", &json!({ "do": "window" })).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(page.ask("other", &json!({})).await, StatusCode::BAD_REQUEST);
        // Another server for the window ends at once.
        serve(
            WINDOW,
            fake.options(),
            &fake.setup.store(),
            Duration::from_secs(9),
        )
        .await
        .unwrap();
        assert_eq!(page.ask("quit", &json!({})).await, StatusCode::NO_CONTENT);
    }))
    .await;
    let mode = fs::metadata(fake.file("key")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[tokio::test]
async fn shows_the_pull_requests_of_the_window_and_opens_what_they_name() {
    let fake = Fake::new();
    fake.during(Box::pin(async {
        let page = Page::new(&fake.address().await);
        let mut events = page.get("events").await;
        page.ask("act", &json!({ "do": "look", "looking": true }))
            .await;
        let state = Page::until(&mut events, |s| {
            s["details"]["findings"]["rows"][0]["path"] == "a.rs" && s["found"] == true
        })
        .await;
        assert_eq!(state["cards"][0]["name"], "#7");

        assert_eq!(
            page.ask("show", &json!({ "pr": "Me/App#7" })).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            page.ask("show", &json!({ "pr": "me/other#1" })).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(page.ask("show", &json!({})).await, StatusCode::NOT_FOUND);

        for (button, call) in [
            ("check", "browse https://ci".to_owned()),
            (
                "finding",
                format!("open {} --focus true", fake.app.join("a.rs").display()),
            ),
            // An agent that tells no process: the workspace in its folder.
            ("session", "select-workspace --workspace S-1".to_owned()),
        ] {
            page.ask("act", &json!({ "do": button, "pr": PR, "i": 0 }))
                .await;
            until(&call, || fake.log().contains(&call)).await;
        }
        // No workspace has the folder any more.
        let other = fake.setup.dir.path().join("other");
        fs::create_dir(&other).unwrap();
        fake.workspaces(&[("S-2", &other)]);
        page.ask("act", &json!({ "do": "session", "pr": PR, "i": 0 }))
            .await;
        let call = format!("new-workspace --cwd {} --focus true", fake.app.display());
        until(&call, || fake.log().contains(&call)).await;
        Page::until(&mut events, |s| {
            s["cards"].as_array().is_some_and(Vec::is_empty)
        })
        .await;

        page.ask("act", &json!({ "do": "sample" })).await;
        let sample = Page::until(&mut events, |s| s["sample"] == true).await;
        let calls = fake.calls();
        page.ask("act", &json!({ "do": "pr", "pr": sample["selected"] }))
            .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(fake.calls(), calls);
        // The page goes away, and the window has no tab of it: so it ends.
        drop(events);
    }))
    .await;
}

#[tokio::test]
async fn shows_the_terminal_of_a_session() {
    let fake = Fake::new();
    // A session of Claude Code in the worktree; its process is this one.
    let notes = fake.setup.dir.path().join("claude/sessions");
    fs::create_dir_all(&notes).unwrap();
    let pid = std::process::id();
    let note = json!({ "sessionId": "s", "cwd": fake.app, "pid": pid, "name": "Work", "entrypoint": "cli" });
    fs::write(notes.join(format!("{pid}.json")), note.to_string()).unwrap();
    fake.during(Box::pin(async {
        let page = Page::new(&fake.address().await);
        let mut events = page.get("events").await;
        let state = Page::until(&mut events, |s| {
            let card = &s["cards"][0];
            card["trees"][0].is_object() && card["sessions"][1].is_object()
        })
        .await;
        assert_eq!(state["cards"][0]["sessions"][1]["text"], "Work");
        let press = async |button: &str, i: u32| {
            fake.put("log", "");
            page.ask("act", &json!({ "do": button, "pr": PR, "i": i }))
                .await;
            until(button, || !fake.calls().is_empty()).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            fake.calls()
        };
        let select = "select-workspace --workspace S-1";
        let focus = "focus-panel --panel T-1 --workspace S-1";
        assert_eq!(press("session", 1).await, [select, focus]);
        assert_eq!(press("tree", 0).await, [select]);
        // Also where its terminal went to a folder below.
        let below = fake.app.join("src");
        fs::create_dir(&below).unwrap();
        fake.workspaces(&[("S-1", &below)]);
        assert_eq!(press("tree", 0).await, [select]);
        // One in another terminal: the workspace in its folder.
        fake.put("env", "claude TERM=x\n");
        assert_eq!(press("session", 1).await, [select]);
        // What fails, such as the browser, leaves the overview alone.
        fake.put("open", &OPEN.replace("log\"\n", "log\"\nexit 1\n"));
        assert_eq!(
            press("pr", 0).await,
            ["browse https://github.com/me/app/pull/7"]
        );
        assert_eq!(page.ask("quit", &json!({})).await, StatusCode::NO_CONTENT);
    }))
    .await;
}

#[tokio::test]
async fn runs_on_while_the_window_has_the_tab() {
    let fake = Fake::new();
    fake.during(Box::pin(async {
        let address = fake.address().await;
        fake.tabs(&[("P-1", &address)]);
        let page = Page::new(&address);
        // Its page is not in memory, but a click on the tab brings it back.
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(page.get("").await.status(), StatusCode::OK);
        // What cmux doesn't tell for a moment ends nothing.
        fs::remove_file(fake.bin().join("workspace")).unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(page.get("").await.status(), StatusCode::OK);
        // The window closes, with its tabs.
        fs::remove_file(fake.bin().join("tree")).unwrap();
    }))
    .await;
}

/// Runs `rlp open` in a terminal of cmux.
fn open(fake: &Fake, args: &[&str]) -> assert_cmd::assert::Assert {
    let mut command = assert_cmd::Command::cargo_bin("rlp").unwrap();
    command
        .arg("--config")
        .arg(fake.setup.dir.path().join("config.toml"));
    command
        .env("CMUX_WORKSPACE_ID", "S-1")
        .env("PATH", fake.path());
    command
        .env("GH_TOKEN", "t")
        .env("HOME", fake.setup.dir.path());
    command.arg("open").args(args).assert()
}

#[tokio::test]
async fn opens_the_page_in_the_dock_once() {
    let fake = Fake::new();
    // A tab that outlasted its server.
    fs::create_dir_all(fake.file("")).unwrap();
    fs::write(fake.file("key"), "\"abc\"").unwrap();
    fs::write(fake.file("W-1.server"), r#"{"port":1,"version":"0.0.1"}"#).unwrap();
    fake.tabs(&[("OLD", "http://127.0.0.1:1/abc/")]);
    open(&fake, &[PR]).success();
    let address = fake.address().await;
    assert!(
        address.ends_with("/abc/") && !address.contains(":1/"),
        "{address}"
    );
    assert_eq!(
        fake.calls(),
        [
            "close-surface --surface OLD --force",
            "right-sidebar set dock --no-focus",
            "new-surface --type browser --placement dock --url about:blank --focus true --json",
            "rpc browser.open_split -",
            "close-surface --surface EMPTY --force",
        ]
    );
    let page: Value =
        serde_json::from_str(&fs::read_to_string(fake.bin().join("page")).unwrap()).unwrap();
    assert_eq!(
        (&page["url"], &page["show_omnibar"]),
        (&json!(address), &json!(false))
    );

    // The second time, it brings the tab to the front.
    fake.tabs(&[("P-1", &address)]);
    fake.put("log", "");
    open(&fake, &[]).success();
    assert_eq!(
        fake.calls(),
        [
            "right-sidebar set dock --no-focus",
            "focus-panel --panel P-1"
        ]
    );
    assert_eq!(fake.address().await, address);

    fake.put("log", "");
    open(&fake, &["me/other#1"]).failure().stderr(contains(
        "no worktree or session of this window has me/other#1",
    ));
    assert_eq!(fake.calls(), Vec::<String>::new());

    // A server of another version makes way for one of this.
    let note: Value = serde_json::from_slice(&fs::read(fake.file("W-1.server")).unwrap()).unwrap();
    fs::write(
        fake.file("W-1.server"),
        json!({ "port": note["port"], "version": "0.0.1" }).to_string(),
    )
    .unwrap();
    open(&fake, &[]).success();
    let new = fake.address().await;
    assert_ne!(new, address);
    Page::new(&new).ask("quit", &json!({})).await;
    until("the end", || !fake.file("W-1.server").exists()).await;
}

#[tokio::test]
async fn needs_cmux() {
    let fake = Fake::new();
    let err = fake.setup.run(&["open"]).await.unwrap_err().to_string();
    assert!(err.contains("no terminal of cmux"), "{err}");
    // One that tells no window, one that fails, and none at all.
    fake.put("identify", "{}");
    open(&fake, &[])
        .failure()
        .stderr(contains("cmux didn't tell /caller/window_id"));
    fs::remove_file(fake.bin().join("identify")).unwrap();
    open(&fake, &[])
        .failure()
        .stderr(contains("cmux identify: "));
    fs::remove_file(fake.bin().join("cmux")).unwrap();
    let env = review_loop::cli::Env {
        cmux: Some("S-1".into()),
        ..fake.setup.env()
    };
    let config = fake.setup.dir.path().join("config.toml");
    let args = ["rlp", "--config", config.to_str().unwrap(), "open"];
    let cli = <review_loop::cli::Cli as clap::Parser>::parse_from(args);
    let err = review_loop::cli::execute(&cli, &env, &mut Vec::new()).await;
    assert_eq!(err.unwrap_err().to_string(), "can't run cmux");
}

#[tokio::test]
async fn says_where_to_look_if_the_server_does_not_start() {
    let fake = Fake::new();
    fs::create_dir_all(fake.file("")).unwrap();
    // Something holds the window, and never answers.
    let lock = fs::File::create(fake.file("W-1.lock")).unwrap();
    lock.lock().unwrap();
    // So does the program that has the port of its last server now.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let note = json!({ "port": port, "version": "0.0.1" });
    fs::write(fake.file("W-1.server"), note.to_string()).unwrap();
    open(&fake, &[])
        .failure()
        .stderr(contains("the overview did not start; see ").and(contains("W-1.log")));
}
