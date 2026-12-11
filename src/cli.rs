//! Command line parsing and output.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use directories::ProjectDirs;

use crate::config::{Config, UserFile};
use crate::pr_ref::PrRef;
use crate::store::{self, Entry, Kind, Store};

/// Work through the findings of AI review bots on pull requests.
#[derive(Debug, Parser)]
#[command(name = "rlp", version, about)]
pub struct Cli {
    /// Print JSON lines instead of text.
    #[arg(long, global = true)]
    pub json: bool,

    /// Use this configuration file instead of the user configuration.
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// List the recorded findings of a pull request.
    List {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
    },
}

/// What a command needs from its surroundings.
#[derive(Debug, Clone)]
pub struct Env {
    /// The directory the command runs in.
    pub cwd: PathBuf,
    /// The default location of the user configuration.
    pub user_config: Option<PathBuf>,
}

impl Env {
    /// The environment of the running process.
    pub fn from_system() -> Result<Self> {
        Ok(Self {
            cwd: std::env::current_dir().context("can't read the current directory")?,
            user_config: ProjectDirs::from("", "", "review-loop")
                .map(|dirs| dirs.config_dir().join("config.toml")),
        })
    }
}

/// Parses `args` (with the program name first) and runs the command.
///
/// Returns the exit code: 0 on success, 2 for invalid arguments and errors.
pub fn run<I, T>(args: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            return u8::try_from(err.exit_code()).unwrap_or(2);
        }
    };
    let result = Env::from_system().and_then(|env| execute(&cli, &env, &mut io::stdout().lock()));
    match result {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("rlp: {err:#}");
            2
        }
    }
}

/// Runs the parsed command and writes its output to `out`.
pub fn execute(cli: &Cli, env: &Env, out: &mut dyn Write) -> Result<()> {
    let Some(command) = &cli.command else {
        return write!(out, "{}", Cli::command().render_help()).map_err(Into::into);
    };
    let user = match &cli.config {
        Some(path) => UserFile::Explicit(path),
        None => UserFile::Default(env.user_config.as_deref()),
    };
    let config = Config::load(user, &env.cwd)?;
    let store = Store::new(match &config.store.dir {
        Some(dir) => dir.clone(),
        None => store::default_dir()?,
    });
    match command {
        Command::List { pr } => list(&store.load(pr)?, cli.json, out),
    }
}

fn list(entries: &[Entry], json: bool, out: &mut dyn Write) -> Result<()> {
    for entry in entries {
        if json {
            writeln!(out, "{}", serde_json::to_string(entry)?)?;
        } else {
            writeln!(out, "{}", describe(entries, entry))?;
        }
    }
    Ok(())
}

/// One line of text about an entry. Stored texts come from pull requests, so
/// line breaks and control characters can't get through to the terminal.
fn describe(entries: &[Entry], entry: &Entry) -> String {
    describe_raw(entries, entry)
        .split_whitespace()
        .map(|word| word.replace(unsafe_char, "?"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Control characters, and the formatting characters that reorder text.
fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
}

fn describe_raw(entries: &[Entry], entry: &Entry) -> String {
    let location = match (&entry.path, entry.line) {
        (Some(path), Some(line)) => format!("{path}:{line}"),
        (Some(path), None) => path.clone(),
        (None, _) => "-".to_owned(),
    };
    let reason = |e: &Entry| e.reason.clone().unwrap_or_default();
    let head = format!("{} {location}", entry.id);
    match (entry.kind, &entry.same_as) {
        (Kind::Fixed, _) => {
            format!("FIXED {head} {}", entry.fixed_sha.as_deref().unwrap_or("-"))
        }
        (Kind::Rejected, None) => format!("REJECTED {head} {}", reason(entry)),
        (Kind::Rejected, Some(same_as)) => match store::root(entries, entry) {
            Some(root) => format!("REPEAT {head} same as {}: {}", root.id, reason(root)),
            None => format!("REPEAT {head} same as {same_as} (not found)"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn exit_codes() {
        assert_eq!(run(["rlp"]), 0);
        assert_eq!(run(["rlp", "--version"]), 0);
        assert_eq!(run(["rlp", "--unknown"]), 2);
        assert_eq!(run(["rlp", "list", "nope"]), 2);
    }

    #[test]
    fn uses_the_default_locations() {
        let dir = tempfile::TempDir::new().unwrap();
        let env = Env {
            cwd: dir.path().to_path_buf(),
            user_config: Some(dir.path().join("config.toml")),
        };
        // No user configuration: the store is in its default directory, which
        // has no records of this pull request.
        let cli = Cli::try_parse_from(["rlp", "list", "octo/never-recorded-by-tests#1"]).unwrap();
        let mut out = Vec::new();
        execute(&cli, &env, &mut out).unwrap();
        assert_eq!(out, b"");
    }
}
