//! `rlp open`: shows the overview in the window of cmux it runs in.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};

use super::Files;
use super::client::{Cmux, window_of};
use crate::cli::Env;
use crate::plugin::VERSION;
use crate::pr_ref::PrRef;
use crate::store::Store;

/// How long a new server has to answer.
const START: Duration = Duration::from_secs(5);
/// How long a server may take to show that it runs: another program may have
/// its port by now.
const ALIVE: Duration = Duration::from_secs(2);
/// How long it may take to find a pull request, for which it may ask GitHub.
const FIND: Duration = Duration::from_secs(30);

/// A server that runs.
struct Server {
    client: Client,
    address: String,
    key: String,
}

impl Server {
    /// The one that notes itself in `files` for `window`, if it answers.
    async fn running(files: &Files, window: &str) -> Result<Option<(Self, String)>> {
        let Some(note) = files.note(window) else {
            return Ok(None);
        };
        let server = Self {
            // Never through a proxy: it is on this machine.
            client: Client::builder().no_proxy().build()?,
            address: format!("http://127.0.0.1:{}", note.port),
            key: files.key()?,
        };
        let page = server.client.get(server.url("")).timeout(ALIVE);
        let page = page.send().await;
        let is_up = page.is_ok_and(|page| page.status() == StatusCode::OK);
        Ok(is_up.then_some((server, note.version)))
    }

    fn url(&self, name: &str) -> String {
        format!("{}/{}/{name}", self.address, self.key)
    }

    /// Asks it for something; whether it did it.
    async fn ask(&self, name: &str, message: &Value) -> Result<bool> {
        let post = self.client.post(self.url(name)).timeout(FIND);
        let post = post.header("origin", &self.address).json(message);
        let answer = post.send().await.context("the overview doesn't answer")?;
        Ok(answer.status().is_success())
    }
}

/// Starts the server of `window`, which outlasts this command.
fn start(files: &Files, window: &str, config: Option<&Path>) -> Result<()> {
    std::fs::create_dir_all(&files.dir)?;
    let log = std::fs::File::create(files.of(window, "log"))?;
    let program = std::env::current_exe().context("can't tell where rlp is")?;
    let mut command = std::process::Command::new(program);
    let config = config.map(std::path::absolute).transpose()?;
    let config = config
        .as_ref()
        .map(|file| [OsStr::new("--config"), file.as_os_str()]);
    command.args(config.into_iter().flatten());
    command.args(["overview", "--cmux", window]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command.stderr(log);
    // The end of the terminal doesn't end it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().context("can't start the overview")?;
    Ok(())
}

/// The server of `window`: the one that runs, if it is of this version, or
/// a new one.
async fn server(files: &Files, window: &str, config: Option<&Path>) -> Result<Server> {
    if let Some((server, version)) = Server::running(files, window).await? {
        if version == VERSION {
            return Ok(server);
        }
        server.ask("quit", &json!({})).await?;
        // Until it let go of the window, a new one would end at once.
        wait_for(async || files.lock(window)).await?;
    }
    start(files, window, config)?;
    let started = wait_for(async || Server::running(files, window).await).await?;
    let log = files.of(window, "log");
    let (server, _) =
        started.with_context(|| format!("the overview did not start; see {}", log.display()))?;
    Ok(server)
}

/// Looks until there is something, but not for ever.
async fn wait_for<T>(look: impl AsyncFn() -> Result<Option<T>>) -> Result<Option<T>> {
    let found = async {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Some(found) = look().await? {
                return Ok(Some(found));
            }
        }
    };
    tokio::time::timeout(START, found).await.unwrap_or(Ok(None))
}

/// Shows the overview, with `pr` if one is named; fails if it can't show
/// that one.
pub async fn open(
    pr: Option<&PrRef>,
    env: &Env,
    config: Option<&Path>,
    store: &Store,
) -> Result<()> {
    let Some(workspace) = &env.cmux else {
        bail!(
            "this is no terminal of cmux; in VS Code, the extension shows the overview: \
             rlp plugin install vscode"
        );
    };
    let window = window_of(&env.path, workspace).await?;
    let files = Files::new(store);
    let server = server(&files, &window, config).await?;
    if let Some(pr) = pr {
        let message = json!({ "pr": pr.to_string() });
        if !server.ask("show", &message).await? {
            bail!("no worktree or session of this window has {pr}");
        }
    }
    let cmux = Cmux {
        path: env.path.clone(),
        window,
    };
    let address = server.url("");
    // A tab that outlasted its server has another port, and shows nothing.
    let mut shown = false;
    for tab in cmux.tabs(&format!("/{}/", server.key)).await? {
        if !shown && cmux.tabs(&address).await?.contains(&tab) {
            cmux.show(&tab).await?;
            shown = true;
        } else {
            cmux.close(&tab).await?;
        }
    }
    if !shown {
        cmux.open_page(&address).await?;
    }
    Ok(())
}
