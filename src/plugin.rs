//! The plugins for Claude Code, Codex and VS Code, which `rlp` carries and
//! installs from a folder of its own, so a plugin always matches the `rlp` it
//! runs.
//!
//! The folder is a marketplace for the two agents, and holds the packed
//! extension for VS Code: `rlp` registers it with the CLI of
//! each agent and installs the plugin from it. When a newer `rlp` runs for
//! the first time, it writes the folder anew and updates the plugin in each
//! agent that has it.

mod lock;
pub mod vscode;

use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::Value;

use self::lock::Lock;
use crate::cli::{Cli, Command, Env};

/// The version of `rlp`, and so of the plugins it carries.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The plugin, by its marketplace, as both agents name it.
const ID: &str = "review-loop@review-loop";

/// The name of the marketplace in the folder.
const MARKETPLACE: &str = "review-loop";

/// The file in the folder that names the version of `rlp` that wrote it.
const MARKER: &str = ".rlp-version";

/// The files of the plugins for the agents, by their path in the folder.
pub const FILES: &[(&str, &str)] = &[
    (
        ".agents/plugins/marketplace.json",
        include_str!("../.agents/plugins/marketplace.json"),
    ),
    (
        ".claude-plugin/marketplace.json",
        include_str!("../.claude-plugin/marketplace.json"),
    ),
    (
        ".claude-plugin/plugin.json",
        include_str!("../.claude-plugin/plugin.json"),
    ),
    (
        ".codex-plugin/mcp.json",
        include_str!("../.codex-plugin/mcp.json"),
    ),
    (
        ".codex-plugin/plugin.json",
        include_str!("../.codex-plugin/plugin.json"),
    ),
    ("hooks/browse.ts", include_str!("../hooks/browse.ts")),
    ("hooks/clip.ts", include_str!("../hooks/clip.ts")),
    ("hooks/draw.tsx", include_str!("../hooks/draw.tsx")),
    ("hooks/ended.ts", include_str!("../hooks/ended.ts")),
    ("hooks/hooks.json", include_str!("../hooks/hooks.json")),
    ("hooks/kept.ts", include_str!("../hooks/kept.ts")),
    ("hooks/layout.ts", include_str!("../hooks/layout.ts")),
    ("hooks/list.tsx", include_str!("../hooks/list.tsx")),
    ("hooks/pr.ts", include_str!("../hooks/pr.ts")),
    ("hooks/read.ts", include_str!("../hooks/read.ts")),
    ("hooks/refresh.ts", include_str!("../hooks/refresh.ts")),
    ("hooks/register.tsx", include_str!("../hooks/register.tsx")),
    ("hooks/remove.tsx", include_str!("../hooks/remove.tsx")),
    ("hooks/rows.ts", include_str!("../hooks/rows.ts")),
    ("hooks/stamp.ts", include_str!("../hooks/stamp.ts")),
    ("hooks/switch.ts", include_str!("../hooks/switch.ts")),
    ("hooks/tabs.tsx", include_str!("../hooks/tabs.tsx")),
    ("hooks/text.ts", include_str!("../hooks/text.ts")),
    ("hooks/version.ts", include_str!("../hooks/version.ts")),
    ("hooks/view.ts", include_str!("../hooks/view.ts")),
    ("hooks/vscode.ts", include_str!("../hooks/vscode.ts")),
    (
        "skills/pr-review-loop/SKILL.md",
        include_str!("../skills/pr-review-loop/SKILL.md"),
    ),
    ("types/index.d.ts", include_str!("../types/index.d.ts")),
];

/// A coding agent or editor that takes the plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    /// Claude Code, with the `claude` CLI.
    Claude,
    /// Codex, with the `codex` CLI.
    Codex,
    /// VS Code, with the `code` CLI.
    Vscode,
}

impl Agent {
    const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Vscode];

    /// The program of its CLI.
    fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Vscode => "code",
        }
    }

    /// Its name on the command line.
    fn name(self) -> &'static str {
        match self {
            Self::Vscode => "vscode",
            _ => self.program(),
        }
    }

    /// How to load the plugin once it is installed.
    fn reload(self) -> &'static str {
        match self {
            Self::Vscode => "Reload the windows of VS Code to load the extension.",
            _ => "Restart the sessions of the agent to load the plugin.",
        }
    }
}

/// The subcommands of `rlp plugin`.
#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// Install the plugin that comes with this rlp into Claude Code, Codex
    /// or VS Code: rlp writes it to a folder of its own and installs it from
    /// there with the CLI of the agent or editor, `claude`, `codex` or
    /// `code`. Run it again to repair an install. Restart the sessions of
    /// the agent, or reload the windows of VS Code, to load it.
    Install {
        /// The agent or editor.
        agent: Agent,
    },
    /// Update the plugin in every agent that has it to the one of this rlp,
    /// also one installed from the marketplace on GitHub. rlp does this by
    /// itself the first time a newer version runs. Prints how to install
    /// the plugin when no agent has it.
    Update,
}

/// What `rlp plugin` did for one agent.
#[derive(Debug, Serialize)]
struct Done {
    action: &'static str,
    agent: Agent,
    version: &'static str,
}

/// Runs `rlp plugin`.
pub async fn execute(
    command: &PluginCommand,
    json: bool,
    env: &Env,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let (action, agents) = match command {
        PluginCommand::Install { agent } => {
            let dir = write(env)?;
            setup(env, *agent, &dir, true).await?;
            stamp(&dir)?;
            ("INSTALLED", vec![*agent])
        }
        PluginCommand::Update => {
            let agents = installed(env).await?;
            if agents.is_empty() {
                return if json {
                    let none = serde_json::json!({"action": "NONE", "message": HOW_TO_INSTALL});
                    writeln!(out, "{none}").map_err(Into::into)
                } else {
                    writeln!(out, "{HOW_TO_INSTALL}").map_err(Into::into)
                };
            }
            update(env, &agents).await?;
            ("UPDATED", agents)
        }
    };
    for &agent in &agents {
        let done = Done {
            action,
            agent,
            version: VERSION,
        };
        if json {
            writeln!(out, "{}", serde_json::to_string(&done)?)?;
        } else {
            writeln!(out, "{action} {} {VERSION}", agent.name())?;
        }
    }
    if !json {
        let mut how: Vec<_> = agents.iter().map(|agent| agent.reload()).collect();
        how.dedup();
        writeln!(out, "{}", how.join("\n"))?;
    }
    Ok(())
}

const HOW_TO_INSTALL: &str = "No agent has the plugin of review-loop. Install it with \
     `rlp plugin install claude` for Claude Code, `rlp plugin install codex` for Codex or \
     `rlp plugin install vscode` for VS Code.";

/// Updates the plugin in `agents`.
async fn update(env: &Env, agents: &[Agent]) -> Result<()> {
    let dir = write(env)?;
    for &agent in agents {
        setup(env, agent, &dir, false).await?;
    }
    stamp(&dir)
}

/// Marks the folder in `dir` as the plugin of this `rlp`, once the agents
/// have it: before, a failed update would never be tried again.
fn stamp(dir: &Path) -> Result<()> {
    // `write` just wrote this folder.
    Ok(fs::write(dir.join(MARKER), format!("{VERSION}\n"))?)
}

/// Updates the plugins once a newer `rlp` runs `cli`, except for `rlp
/// plugin update`, which does it itself, and says so on stderr. `rlp plugin
/// install` updates the other agents first, as it marks the folder as new.
/// Does nothing if `env.heal` is off, as in a development build.
pub async fn heal_before(cli: &Cli, env: &Env) {
    if !env.heal
        || matches!(
            cli.command,
            None | Some(Command::Plugin(PluginCommand::Update))
        )
    {
        return;
    }
    if let Some(news) = heal(env).await {
        eprintln!("rlp: {news}");
    }
}

/// Updates the plugin in every agent that has it if an older `rlp` wrote the
/// folder of the plugins, and returns what to tell about it. Does nothing
/// without the folder: then no plugin came from `rlp`.
pub async fn heal(env: &Env) -> Option<String> {
    let data = env.data_dir.as_deref()?;
    let written = fs::read_to_string(data.join("plugin").join(MARKER)).ok()?;
    if !older(written.trim(), VERSION) {
        return None;
    }
    // Several calls of `rlp` start at once, for example from the band.
    let lock = Lock::take(data)?;
    let result = async {
        let agents = installed(env).await?;
        update(env, &agents).await?;
        anyhow::Ok(agents)
    }
    .await;
    drop(lock);
    Some(match result {
        Ok(agents) if agents.is_empty() => format!("wrote the plugin {VERSION}"),
        Ok(agents) => {
            let names: Vec<_> = agents.iter().map(|a| a.name()).collect();
            format!(
                "updated the plugin to {VERSION} for {}; restart their sessions or reload their windows to load it",
                names.join(", ")
            )
        }
        Err(err) => format!("can't update the plugin to {VERSION}: {err:#}"),
    })
}

/// Whether the version `written` is older than `current`; a version that
/// can't be read counts as older.
fn older(written: &str, current: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> { v.split('.').map(|n| n.parse().ok()).collect() };
    match (parse(written), parse(current)) {
        (Some(written), Some(current)) => written < current,
        // Such as `0.2.0-rc.1`: only another version is older.
        _ => written != current,
    }
}

/// Writes the plugins to their folder anew and returns it.
fn write(env: &Env) -> Result<PathBuf> {
    let data = env
        .data_dir
        .as_deref()
        .context("can't find the home directory")?;
    let dir = data.join("plugin");
    let new = data.join("plugin.new");
    let _ = fs::remove_dir_all(&new);
    let extension = vscode::package()?;
    let files = FILES
        .iter()
        .map(|(path, content)| (*path, content.as_bytes()))
        .chain([(vscode::PACKAGE, extension.as_slice())]);
    for (path, content) in files {
        let file = new.join(path);
        let parent = file.parent().unwrap_or(&new);
        fs::create_dir_all(parent).with_context(|| format!("can't create {}", parent.display()))?;
        fs::write(&file, content).with_context(|| format!("can't write {}", file.display()))?;
    }
    // The version of the agents stays until `stamp` tells they are updated.
    if let Ok(old) = fs::read(dir.join(MARKER)) {
        fs::write(new.join(MARKER), old)?;
    }
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("can't remove {}", dir.display()))?;
    }
    fs::rename(&new, &dir).with_context(|| format!("can't move {}", new.display()))?;
    Ok(dir)
}

/// The agents whose CLI is on the `PATH` and that have the plugin.
async fn installed(env: &Env) -> Result<Vec<Agent>> {
    let mut agents = Vec::new();
    for agent in Agent::ALL {
        let args: &[&str] = match agent {
            Agent::Claude => &["plugin", "list", "--json"],
            // Without the marketplace, Codex also lists its remote
            // marketplaces, and waits for them as long as they don't answer.
            Agent::Codex => &["plugin", "list", "-m", MARKETPLACE, "--json"],
            Agent::Vscode => &["--list-extensions"],
        };
        let Some(list) = run(env, agent, args.iter().map(OsStr::new)).await? else {
            continue;
        };
        if lists(agent, &list)? {
            agents.push(agent);
        }
    }
    Ok(agents)
}

/// Whether `list`, the plugins as the CLI of `agent` lists them, holds the
/// plugin.
fn lists(agent: Agent, list: &str) -> Result<bool> {
    let parsed = || -> Result<Value> {
        serde_json::from_str(list)
            .with_context(|| format!("can't read the plugins of {}", agent.program()))
    };
    let has = |entries: &Value, key: &str| {
        entries
            .as_array()
            .is_some_and(|all| all.iter().any(|p| p[key] == ID))
    };
    Ok(match agent {
        Agent::Claude => has(&parsed()?, "id"),
        Agent::Codex => has(&parsed()?["installed"], "pluginId"),
        Agent::Vscode => list
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case(vscode::ID)),
    })
}

/// Registers the folder `dir` as the marketplace of the plugin with `agent`
/// and installs or updates the plugin from it.
async fn setup(env: &Env, agent: Agent, dir: &Path, install: bool) -> Result<()> {
    let extension = dir.join(vscode::PACKAGE);
    let dir = dir.as_os_str();
    let steps: Vec<Vec<&OsStr>> = match agent {
        // Adding the folder points a marketplace of the same name, such as
        // the one on GitHub, at it, and keeps its plugin installed.
        Agent::Claude => {
            let mut steps = vec![args(&["plugin", "marketplace", "add"], dir)];
            if install {
                steps.push(args(&["plugin", "install", ID], OsStr::new("--json")));
            }
            steps.push(args(&["plugin", "update", ID], OsStr::new("--json")));
            steps
        }
        // Codex refuses to point a marketplace at another source: the old
        // one goes first, and its plugin with it.
        Agent::Codex => {
            let mut steps = Vec::new();
            if codex_has_other_marketplace(env, dir).await? {
                steps.push(args(
                    &["plugin", "marketplace", "remove"],
                    OsStr::new(MARKETPLACE),
                ));
            }
            steps.push(args(&["plugin", "marketplace", "add"], dir));
            steps.push(args(&["plugin", "add"], OsStr::new(ID)));
            steps
        }
        // Forced, it also takes the place of the same version.
        Agent::Vscode => vec![args(
            &["--force", "--install-extension"],
            extension.as_os_str(),
        )],
    };
    for step in steps {
        found(env, agent, step).await?;
    }
    Ok(())
}

/// `first` and then `last`, as arguments.
fn args<'a>(first: &'a [&'a str], last: &'a OsStr) -> Vec<&'a OsStr> {
    first.iter().map(OsStr::new).chain([last]).collect()
}

/// Whether Codex has a marketplace of the plugin's name with another source
/// than `dir`.
async fn codex_has_other_marketplace(env: &Env, dir: &OsStr) -> Result<bool> {
    let args: &[&str] = &["plugin", "marketplace", "list", "--json"];
    let list = found(env, Agent::Codex, args.iter().map(OsStr::new)).await?;
    let list: Value =
        serde_json::from_str(&list).context("can't read the marketplaces of codex")?;
    Ok(list["marketplaces"].as_array().is_some_and(|all| {
        all.iter().any(|m| {
            m["name"] == MARKETPLACE
                && m["marketplaceSource"]["source"].as_str().map(OsStr::new) != Some(dir)
        })
    }))
}

/// Runs the CLI of `agent` with `args` and returns what it printed; fails if
/// it isn't on the `PATH`.
async fn found<I, S>(env: &Env, agent: Agent, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run(env, agent, args).await?.with_context(|| {
        let missing = format!("can't find `{}` on the PATH", agent.program());
        match agent {
            Agent::Vscode => format!("{missing}: {}", vscode::NO_CLI),
            _ => missing,
        }
    })
}

/// Runs the CLI of `agent` with `args` and returns what it printed, or
/// `None` if it isn't on the `PATH`.
async fn run<I, S>(env: &Env, agent: Agent, args: I) -> Result<Option<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let program = agent.program();
    let args: Vec<_> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    let mut command = tokio::process::Command::new(program);
    command
        .args(&args)
        .env("PATH", &env.path)
        .stdin(std::process::Stdio::null())
        // A CLI that doesn't answer in time ends with the wait for it.
        .kill_on_drop(true);
    let output = match tokio::time::timeout(env.agent_timeout, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Ok(Err(err)) => return Err(err).with_context(|| format!("can't run {program}")),
        Err(_) => {
            let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
            bail!(
                "`{program} {}` didn't answer within {:?}",
                args.join(" "),
                env.agent_timeout
            );
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let said = [stderr.trim(), stdout.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("no output");
        bail!("{program} failed: {said}");
    }
    Ok(Some(stdout))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(older("0.1.8", "0.1.9"));
        assert!(older("0.1.9", "0.1.10"));
        assert!(older("0.9.0", "1.0.0"));
        assert!(older("nonsense", "0.1.9"));
        assert!(!older("0.1.9", "0.1.9"));
        assert!(!older("0.2.0", "0.1.9"));
        assert!(!older("0.2.0-rc.1", "0.2.0-rc.1"));
        assert!(older("0.1.9", "0.2.0-rc.1"));
    }

    /// Every file of the plugins in the repository is in [`FILES`], so a
    /// new one can't be missed. Tests of the hooks stay out.
    #[test]
    fn carries_every_file_of_the_plugins() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut found = Vec::new();
        for dir in [
            ".agents",
            ".claude-plugin",
            ".codex-plugin",
            "hooks",
            "skills",
            "types",
        ] {
            collect(root, &root.join(dir), &mut found);
        }
        found.retain(|p| !p.contains(".test."));
        found.sort();
        let mut carried: Vec<_> = FILES.iter().map(|(p, _)| (*p).to_owned()).collect();
        carried.sort();
        assert_eq!(carried, found);
    }

    pub(crate) fn collect(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(root, &path, found);
            } else {
                let rel = path.strip_prefix(root).unwrap();
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}
