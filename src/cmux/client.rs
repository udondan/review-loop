//! Talks to cmux through its command line.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const TIMEOUT: Duration = Duration::from_secs(10);

/// cmux, for one of its windows.
#[derive(Debug, Clone)]
pub(super) struct Cmux {
    /// The `PATH` to find programs in.
    pub path: OsString,
    pub window: String,
}

/// Runs a program with `input`, and returns what it printed.
async fn run(path: &OsString, program: &str, args: &[&str], input: &str) -> Result<String> {
    let mut command = Command::new(program);
    command.args(args).env("PATH", path).env("CMUX_QUIET", "1");
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    command.stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command
        .spawn()
        .with_context(|| format!("can't run {program}"))?;
    let mut stdin = child.stdin.take().context("no way to its input")?;
    // A program that reads nothing may have ended already.
    let _ = stdin.write_all(input.as_bytes()).await;
    drop(stdin);
    let slow = format!("{program} doesn't answer");
    let output = tokio::time::timeout(TIMEOUT, child.wait_with_output());
    let output = output.await.context(slow)??;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{program} {}: {}", args[0], error.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The worktree a folder is in, or the folder itself: a terminal may have gone
/// to one below it, and a worktree may lie in another one.
fn checkout_of(folder: &Path) -> PathBuf {
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    let root = folder.ancestors().find(|dir| dir.join(".git").exists());
    root.unwrap_or(&folder).to_owned()
}

/// The text at `path` in `value`.
fn text(value: &Value, path: &str) -> Result<String> {
    let found = value.pointer(path).and_then(Value::as_str);
    found
        .map(str::to_owned)
        .with_context(|| format!("cmux didn't tell {path}"))
}

/// The window that has `workspace`.
pub(super) async fn window_of(path: &OsString, workspace: &str) -> Result<String> {
    let args = ["identify", "--workspace", workspace, "--id-format", "both"];
    let said = run(path, "cmux", &args, "").await?;
    text(&serde_json::from_str(&said)?, "/caller/window_id")
}

impl Cmux {
    async fn run(&self, args: &[&str]) -> Result<String> {
        let window = ["--window", self.window.as_str()];
        run(&self.path, "cmux", &[args, &window].concat(), "").await
    }

    /// The workspaces with their folders.
    async fn workspaces(&self) -> Result<Vec<(String, PathBuf)>> {
        let said = self.run(&["workspace", "list", "--json"]).await?;
        let said: Value = serde_json::from_str(&said)?;
        let all = said["workspaces"].as_array().into_iter().flatten();
        let pair = |w: &Value| {
            let folder = w["current_directory"].as_str()?;
            Some((w["id"].as_str()?.to_owned(), folder.into()))
        };
        Ok(all.filter_map(pair).collect())
    }

    /// The folders of the workspaces, each once.
    pub async fn folders(&self) -> Result<Vec<PathBuf>> {
        let all = self.workspaces().await?.into_iter();
        let mut folders: Vec<PathBuf> = all.map(|(_, folder)| folder).collect();
        folders.sort();
        folders.dedup();
        Ok(folders)
    }

    /// The tabs whose address has `part` in it.
    pub async fn tabs(&self, part: &str) -> Result<Vec<String>> {
        let said = self.run(&["tree", "--json", "--id-format", "both"]).await?;
        let mut found = Vec::new();
        collect(&serde_json::from_str(&said)?, part, &mut found);
        Ok(found)
    }

    async fn show_dock(&self) -> Result<()> {
        let args = ["right-sidebar", "set", "dock", "--no-focus"];
        self.run(&args).await.map(drop)
    }

    /// Brings a tab of the Dock to the front.
    pub async fn show(&self, tab: &str) -> Result<()> {
        self.show_dock().await?;
        self.run(&["focus-panel", "--panel", tab]).await.map(drop)
    }

    /// Opens `url` in the Dock without an address bar. cmux can only do that
    /// next to another browser: so it opens an empty one, the page beside it,
    /// and closes the empty one. In a Dock with other tabs, the page gets a
    /// half of its own.
    pub async fn open_page(&self, url: &str) -> Result<()> {
        self.show_dock().await?;
        let args = [
            "new-surface",
            "--type",
            "browser",
            "--placement",
            "dock",
            "--url",
            "about:blank",
            "--focus",
            "true",
            "--json",
        ];
        let empty = serde_json::from_str(&self.run(&args).await?)?;
        let empty = text(&empty, "/dock_surface_id")?;
        let page = json!({
            "window_id": self.window,
            "workspace_id": self.window,
            "surface_id": empty,
            "url": url,
            "focus": true,
            "show_omnibar": false,
        });
        // Not as an argument, where other programs could read the key.
        let args = ["rpc", "browser.open_split", "-"];
        let opened = run(&self.path, "cmux", &args, &page.to_string()).await;
        self.close(&empty).await?;
        opened.map(drop)
    }

    pub async fn close(&self, tab: &str) -> Result<()> {
        let args = ["close-surface", "--surface", tab, "--force"];
        self.run(&args).await.map(drop)
    }

    /// Opens a file in a tab of cmux.
    pub async fn open_file(&self, file: &str) -> Result<()> {
        self.run(&["open", file, "--focus", "true"]).await.map(drop)
    }

    /// Shows the workspace in `folder`, or a new one.
    pub async fn open_folder(&self, folder: &Path) -> Result<()> {
        let all = self.workspaces().await?;
        let is_it = |(_, at): &&(String, PathBuf)| at == folder || checkout_of(at) == folder;
        if let Some((workspace, _)) = all.iter().find(is_it) {
            return self.select(workspace).await;
        }
        let folder = folder.to_string_lossy();
        let args = ["new-workspace", "--cwd", &folder, "--focus", "true"];
        self.run(&args).await.map(drop)
    }

    async fn select(&self, workspace: &str) -> Result<()> {
        let args = ["select-workspace", "--workspace", workspace];
        self.run(&args).await.map(drop)
    }

    /// Shows the terminal that a process runs in; false if it is none of
    /// cmux.
    pub async fn show_process(&self, pid: u64) -> Result<bool> {
        // With its environment, where cmux notes the terminal.
        let args = ["eww", "-o", "command=", "-p", &pid.to_string()];
        let said = run(&self.path, "ps", &args, "").await?;
        let find = |name: &str| {
            let mut words = said.split_whitespace();
            words.find_map(|word| word.strip_prefix(name)?.strip_prefix('='))
        };
        let (Some(terminal), Some(workspace)) =
            (find("CMUX_SURFACE_ID"), find("CMUX_WORKSPACE_ID"))
        else {
            return Ok(false);
        };
        // It may be in another window.
        let window = window_of(&self.path, workspace).await?;
        let there = Self {
            window,
            path: self.path.clone(),
        };
        there.select(workspace).await?;
        let args = ["focus-panel", "--panel", terminal, "--workspace", workspace];
        there.run(&args).await.map(|_| true)
    }

    /// Opens a web page in the browser of the system.
    pub async fn browse(&self, url: &str) -> Result<()> {
        run(&self.path, "open", &[url], "").await.map(drop)
    }
}

/// Collects the IDs of the tabs with `part` in their address.
fn collect(value: &Value, part: &str, found: &mut Vec<String>) {
    if value["url"].as_str().is_some_and(|url| url.contains(part)) {
        found.extend(value["id"].as_str().map(str::to_owned));
    }
    let list = value.as_array().into_iter().flatten();
    let fields = value.as_object().into_iter().flat_map(|o| o.values());
    for inner in list.chain(fields) {
        collect(inner, part, found);
    }
}
