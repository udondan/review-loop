//! `rlp overview`: the pull requests of a window of an editor or a terminal,
//! for a page that shows them. It finds them, keeps them fresh and does what
//! the page asks for. The window, its host, starts it, tells it on stdin what
//! it is and what the user does, and reads from stdout what to show and what
//! to open. Both are lines of JSON.
//!
//! What the host tells has the name of what to do in `do`; see [`protocol::Message`].
//! What it is told is an object with one of these keys:
//!
//! - `state`: what the page shows now; see [`protocol::Page`].
//! - `open`: what to open; see [`protocol::Open`].
//! - `found`: the answer to `find`, with the pull request asked for in `pr`,
//!   and in `name` its name here, or null if the overview can't show it.
//! - `log`: a line for a log.

mod ask;
mod cache;
mod details;
mod discover;
mod entry;
mod fresh;
mod git;
mod places;
mod press;
mod protocol;
mod read;
mod sample;
mod search;
mod state;
mod switches;
mod window;

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use futures_util::future::LocalBoxFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::Serialize;
use serde_json::json;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout};

use ask::Ask;
pub use ask::Output;
use cache::{Cache, Memory};
use details::{Details, bots_of, details, tab_of, tabs};
use discover::{Found, Parents, first_dir};
pub use discover::{Rlp, Tools};
use entry::List;
use places::place_of;
use protocol::{Busy, Page, Window, versions};
use read::{Reader, now_ms};
use sample::Sample;
use search::Search;
use state::{Card, Entries, State, card, ordered, totals};
use switches::Switch;
use window::{OpenPull, Repo, Row, Session, Work};

/// How often it looks whether rlp changed what it keeps of a pull request: a
/// look at the time of a file, which asks neither rlp nor GitHub.
const TICK: Duration = Duration::from_millis(1_500);
/// How long changes are gathered before the page is drawn.
const DRAW: Duration = Duration::from_millis(100);
/// How long a command of rlp may take.
const TIMEOUT: Duration = Duration::from_mins(1);

/// What is running came to.
#[derive(Debug)]
enum Done {
    Found(Found),
    Listed(Vec<(String, Option<Vec<OpenPull>>)>),
    Read(Ask, Output, Duration),
    /// The bots of the checkout.
    Plain(Output),
    Switched(Switch, Output),
}

/// What `run` needs beside its input and output.
#[derive(Debug)]
pub struct Options {
    pub tools: Tools,
    /// The folder for what was read of each pull request.
    pub cache: PathBuf,
    /// The file for what the user chose in the window.
    pub memory: Option<PathBuf>,
}

/// Runs the overview until `input` ends.
pub async fn run(
    options: Options,
    input: impl AsyncBufRead + Unpin,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let mut view = Overview::new(options);
    let mut lines = input.lines();
    let mut running = FuturesUnordered::new();
    let mut tick = interval(TICK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let draw = view.draw_at;
        tokio::select! {
            line = lines.next_line() => match line? {
                Some(line) => view.take(&line),
                None => return Ok(()),
            },
            Some(done) = running.next() => view.done(done),
            _ = tick.tick() => view.tick(),
            () = sleep_until(draw.unwrap_or_else(Instant::now)), if draw.is_some() => view.draw(),
        }
        view.start_reads();
        running.extend(view.jobs.drain(..));
        for line in view.out.drain(..) {
            writeln!(out, "{line}")?;
        }
        out.flush()?;
    }
}

struct Overview {
    tools: Tools,
    memory: Memory,
    reader: Reader,
    window: Window,
    looking: bool,

    repos: Vec<Repo>,
    /// The repositories when GitHub was last asked for the open pull requests.
    listed: Vec<Repo>,
    work: Work,
    parents: Parents,
    rows: Vec<Row>,
    /// When worktrees and sessions were looked for, and the open ones listed.
    local_at: i64,
    open_at: i64,
    /// The search that runs, and the one to start after it.
    search: Option<Search>,
    next: Option<Search>,

    /// What shows, as the page knows it.
    cards: Vec<Card>,
    shown: Option<(String, Details)>,
    selected: Option<String>,
    sample: Option<Sample>,
    busy: Option<Busy>,
    failed: Option<String>,
    plain: Option<List>,

    draw_at: Option<Instant>,
    /// The state sent last.
    sent: String,
    out: Vec<String>,
    jobs: Vec<LocalBoxFuture<'static, Done>>,
}

impl Overview {
    fn new(options: Options) -> Self {
        Self {
            tools: options.tools,
            memory: Memory::new(options.memory.as_deref()),
            reader: Reader::new(Cache::new(options.cache)),
            window: Window::default(),
            looking: false,
            repos: Vec::new(),
            listed: Vec::new(),
            work: Work::default(),
            parents: Parents::new(),
            rows: Vec::new(),
            local_at: 0,
            open_at: 0,
            search: None,
            next: None,
            cards: Vec::new(),
            shown: None,
            selected: None,
            sample: None,
            busy: None,
            failed: None,
            plain: None,
            draw_at: None,
            sent: String::new(),
            out: Vec::new(),
            jobs: Vec::new(),
        }
    }

    fn tell(&mut self, key: &str, value: impl Serialize) {
        self.out.push(json!({ key: value }).to_string());
    }

    // --- What shows ---

    fn entries(&self) -> &Entries {
        self.sample
            .as_ref()
            .map_or(&self.reader.entries, |s| &s.entries)
    }

    /// The pull requests that show, in their order.
    fn rows_shown(&self) -> Vec<(&Row, State)> {
        if let Some(sample) = &self.sample {
            let mut rows = ordered(&sample.rows, &sample.entries);
            rows.retain(|(row, _)| !sample.removed.contains(&row.pr));
            return rows;
        }
        let mut rows = ordered(&self.rows, &self.reader.entries);
        let (now, setting) = (now_ms(), &self.window.keep_merged);
        rows.retain(|(row, state)| self.memory.shows(&row.pr, *state, setting, now));
        rows
    }

    /// Whether the number alone names a pull request.
    fn is_short(&self, pr: &str) -> bool {
        if self.sample.is_some() {
            return pr.starts_with(sample::REPO);
        }
        let name = pr.split('#').next().unwrap_or_default();
        let [repo] = &self.repos[..] else {
            return false;
        };
        repo.remotes
            .values()
            .any(|own| own.eq_ignore_ascii_case(name))
    }

    /// Draws several changes at once.
    fn draw_soon(&mut self) {
        self.draw_at.get_or_insert_with(|| Instant::now() + DRAW);
    }

    fn draw(&mut self) {
        if self.sample.is_none() {
            let rows = ordered(&self.rows, &self.reader.entries);
            let rows = rows.iter().map(|(row, state)| (&row.pr, *state));
            self.memory.note(rows, now_ms());
        }
        self.send();
    }

    /// Tells the state, unless the page shows it already.
    fn send(&mut self) {
        self.draw_at = None;
        let rows = self.rows_shown();
        let host = self.window.pid;
        let entries = self.entries();
        let cards: Vec<_> = rows
            .iter()
            .map(|&(row, state)| {
                let place = |s: &Session| {
                    let real = self.sample.is_none().then_some(s)?;
                    place_of(real, &self.parents, host)
                };
                let short = self.is_short(&row.pr);
                card((row, state), entries.get(&row.pr), short, place)
            })
            .collect();
        let totals = totals(&rows);
        let chosen = cards.iter().find(|c| Some(&c.pr) == self.selected.as_ref());
        let chosen = chosen.or(cards.first()).map(|c| c.pr.clone());
        let shown = chosen.map(|pr| {
            let details = details(entries.get(&pr));
            (pr, details)
        });
        self.cards = cards;
        self.shown = shown;

        let entry = self.shown.as_ref().map(|(pr, _)| self.entries().get(pr));
        let is_sample = self.sample.is_some();
        let found = is_sample || self.open_at > 0;
        let plain = self.plain.as_ref();
        let page = Page {
            cards: &self.cards,
            selected: self.shown.as_ref().map(|(pr, _)| pr),
            details: self.shown.as_ref().map(|(_, details)| details),
            tabs: entry.map(tabs),
            tab: entry.map(|entry| tab_of(self.memory.tab(), entry)),
            busy: self.busy.as_ref(),
            failed: self.failed.as_ref(),
            plain: plain
                .filter(|_| !is_sample && found && self.cards.is_empty())
                .map(|list| bots_of(Some(list), false)),
            versions: versions(self.window.version.as_deref(), env!("CARGO_PKG_VERSION")),
            sample: is_sample,
            totals,
            found,
            paused: self.reader.paused().filter(|_| !is_sample),
        };
        let line = json!({ "state": page }).to_string();
        // An unchanged page is left alone, with its scroll position and hover.
        if line != self.sent {
            self.sent.clone_from(&line);
            self.out.push(line);
        }
    }

    // --- Reading ---

    fn rlp(&self, args: Vec<String>, cwd: &[PathBuf]) -> LocalBoxFuture<'static, Output> {
        let Some(dir) = first_dir(cwd) else {
            // Anywhere else, it could change another checkout.
            let stderr = "rlp: the folder is gone".to_owned();
            let gone = Output {
                stderr,
                ..Output::default()
            };
            return Box::pin(std::future::ready(gone));
        };
        let job = (self.tools.rlp)(args, dir);
        Box::pin(async { timeout(TIMEOUT, job).await.unwrap_or_default() })
    }

    /// Runs what the reader asks for.
    fn start_reads(&mut self) {
        for ask in std::mem::take(&mut self.reader.asks) {
            let job = self.rlp(ask.args(), &ask.cwd);
            let started = Instant::now();
            self.jobs.push(Box::pin(async move {
                let got = job.await;
                Done::Read(ask, got, started.elapsed())
            }));
        }
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Found(found) => self.discovered(found),
            Done::Listed(lists) => self.listed(lists),
            Done::Read(ask, got, took) => {
                let code = got.code.map_or("stopped".to_owned(), |c| c.to_string());
                let args = ask.args()[1..].join(" ");
                self.tell(
                    "log",
                    format!("rlp {args}: {code} in {} ms", took.as_millis()),
                );
                self.reader.got(&ask, &got);
                if self.reader.is_idle() {
                    self.reader.read_details(&self.rows);
                }
                self.draw_soon();
            }
            Done::Plain(got) => {
                let list = serde_json::from_str(&got.stdout);
                self.plain = list.ok().filter(|_| got.code == Some(0));
                self.draw_soon();
            }
            Done::Switched(switch, got) => self.switched(switch, &got),
        }
    }
}
