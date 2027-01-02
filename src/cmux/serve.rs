//! Runs the overview of a window of cmux, and the server that shows it.

use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader, DuplexStream, duplex};
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::{LocalSet, spawn_local};

use super::client::Cmux;
use super::{Files, Note, act, http};
use crate::overview::{self, Options};
use crate::plugin::VERSION;
use crate::store::{Store, replace};

/// How often it looks for the workspaces of the window, and for the page.
pub const LOOK: Duration = Duration::from_secs(10);

/// How many looks in a row may find no page before it ends.
const MISSES: u32 = 3;

/// What the page, the overview and cmux share.
pub(super) struct Hub {
    pub port: u16,
    pub key: String,
    /// What the page shows.
    pub state: watch::Sender<String>,
    /// Counts the open pages by their receivers.
    pub pages: watch::Sender<()>,
    pub quit: Notify,
    say: mpsc::UnboundedSender<String>,
    finds: RefCell<Vec<(String, oneshot::Sender<Option<String>>)>>,
    cmux: Cmux,
}

impl Hub {
    /// Tells the overview something.
    pub fn say(&self, message: &Value) {
        // Once it ended, so does the server.
        let _ = self.say.send(format!("{message}\n"));
    }

    /// Shows a pull request; false if the overview can't.
    pub async fn show(&self, pr: &str) -> bool {
        let (found, name) = oneshot::channel();
        self.finds.borrow_mut().push((pr.to_owned(), found));
        self.say(&json!({ "do": "find", "pr": pr }));
        let Ok(Some(name)) = name.await else {
            return false;
        };
        self.say(&json!({ "do": "show", "pr": name }));
        true
    }

    /// Takes a line of the overview.
    fn take(self: &Rc<Self>, line: &str) {
        let mut message: Value = serde_json::from_str(line).unwrap_or_default();
        if let Some(state) = message.get("state") {
            self.state.send_replace(state.to_string());
        }
        if let Some(found) = message.get("found") {
            let pr = found["pr"].as_str().unwrap_or_default();
            let mut finds = self.finds.borrow_mut();
            for (_, answer) in finds.extract_if(.., |(asked, _)| asked == pr) {
                let _ = answer.send(found["name"].as_str().map(str::to_owned));
            }
        }
        if let Some(log) = message["log"].as_str() {
            eprintln!("{log}");
        }
        if let Some(what) = message.get_mut("open").map(Value::take) {
            let hub = self.clone();
            spawn_local(async move {
                if let Err(error) = act::open(&hub.cmux, &what).await {
                    eprintln!("can't open it: {error:#}");
                }
            });
        }
    }

    /// Whether the window has the page. One that shows it is open for sure,
    /// and `rlp open` waits for a search before it opens the page.
    async fn is_open(&self) -> bool {
        let part = format!("/{}/", self.key);
        self.pages.receiver_count() > 0
            || !self.finds.borrow().is_empty()
            || self
                .cmux
                .tabs(&part)
                .await
                .is_ok_and(|tabs| !tabs.is_empty())
    }

    /// Tells the overview the folders of the window.
    fn tell(&self, folders: &[PathBuf]) {
        self.say(&json!({ "do": "window", "folders": folders }));
    }

    /// Follows the window, whose folders are `known`, until it has the page
    /// no more.
    async fn follow(&self, mut known: Vec<PathBuf>, every: Duration) {
        let mut misses = 0;
        loop {
            misses = if self.is_open().await { 0 } else { misses + 1 };
            if misses >= MISSES {
                return;
            }
            // Where cmux doesn't tell them, those known stay.
            let folders = self.cmux.folders().await;
            if let Some(folders) = folders.ok().filter(|folders| *folders != known) {
                self.tell(&folders);
                known = folders;
            }
            if self.pages.receiver_count() == 0 {
                self.say(&json!({ "do": "look", "looking": false }));
            }
            tokio::time::sleep(every).await;
        }
    }
}

/// Hands on what the overview writes, line by line.
struct Lines {
    told: mpsc::UnboundedSender<String>,
    rest: Vec<u8>,
}

impl Write for Lines {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.rest.extend(data);
        while let Some(end) = self.rest.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            // It fails only once the server ends.
            let _ = self.told.send(String::from_utf8_lossy(&line).into_owned());
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Takes what the overview says.
fn listen(
    mut told: mpsc::UnboundedReceiver<String>,
    hub: &Rc<Hub>,
) -> impl Future<Output = ()> + '_ {
    let lines = stream::poll_fn(move |cx| told.poll_recv(cx));
    lines.for_each(async |line| hub.take(&line))
}

/// Hands on what the overview is told.
fn forward(
    mut said: mpsc::UnboundedReceiver<String>,
    input: DuplexStream,
) -> impl Future<Output = DuplexStream> {
    let lines = stream::poll_fn(move |cx| said.poll_recv(cx));
    lines.fold(input, async |mut input, line| {
        // It fails only once the overview ended, and the server with it.
        let _ = input.write_all(line.as_bytes()).await;
        input
    })
}

/// Serves the overview of `window` until the window closes or has the page
/// no more. Does nothing if another server does that already.
pub async fn serve(window: &str, options: Options, store: &Store, every: Duration) -> Result<()> {
    let files = Files::new(store);
    let Some(_lock) = files.lock(window)? else {
        return Ok(());
    };
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("can't open a port on this machine")?;
    let port = listener.local_addr()?.port();
    let (say, said) = mpsc::unbounded_channel();
    let hub = Rc::new(Hub {
        port,
        key: files.key()?,
        state: watch::Sender::new("null".to_owned()),
        pages: watch::Sender::new(()),
        quit: Notify::new(),
        say,
        finds: RefCell::default(),
        cmux: Cmux {
            path: options.tools.path.clone(),
            window: window.to_owned(),
        },
    });
    let (input, output) = duplex(64 * 1024);
    let options = Options {
        memory: Some(files.of(window, "memory")),
        ..options
    };
    let note = Note {
        port,
        version: VERSION.to_owned(),
    };
    // Before anyone can ask for a pull request of the window.
    let folders = hub.cmux.folders().await?;
    hub.tell(&folders);
    replace(&files.of(window, "server"), &note)?;
    let (tell, told) = mpsc::unbounded_channel();
    let mut lines = Lines {
        told: tell,
        rest: Vec::new(),
    };
    let done = LocalSet::new()
        .run_until(async {
            tokio::select! {
                done = overview::run(options, BufReader::new(output), &mut lines) => done,
                _ = forward(said, input) => Ok(()),
                () = listen(told, &hub) => Ok(()),
                () = http::accept(listener, hub.clone()) => Ok(()),
                () = hub.follow(folders, every) => Ok(()),
                () = hub.quit.notified() => Ok(()),
            }
        })
        .await;
    let _ = fs::remove_file(files.of(window, "server"));
    done
}
