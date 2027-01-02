//! Command line parsing and output.

pub(crate) mod bots;
mod counts;
pub(crate) mod gate;
pub(crate) mod merge;
mod offline;
pub mod overview;
pub(crate) mod recent;
pub(crate) mod rule;
mod waive;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, CommandFactory, Parser, Subcommand};
use directories::ProjectDirs;

use crate::app::ready::{BotReady, Readiness, behind_word};
use crate::app::report::Report;
use crate::app::request::Asked;
use crate::app::status::{OpenThread, Status};
use crate::app::watch::{End, Event};
use crate::app::{self, Checked, Ctx, FindingId};
use crate::config::{Config, UserFile};
use crate::forge::github::GitHub;
use crate::forge::kept::Kept;
use crate::forge::{Check, Forge};
use crate::matcher::templates;
pub use crate::plugin::PluginCommand;
use crate::pr_ref::PrRef;
use crate::store::{self, Entry, Kind, Session, Store};
use crate::text::one_line;
pub use bots::{BotsArgs, BotsCommand};
use counts::{limit, streak};
pub use gate::GateArgs;
pub use merge::{MergeArgs, NotMerged};
pub use overview::OverviewArgs;
pub use rule::RuleCommand;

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

/// How a finding was fixed.
#[derive(Debug, Args)]
pub struct Fix {
    /// The commit with the fix. Default: the commit checked out here, if
    /// this is a checkout of the branch of the pull request; else its head.
    #[arg(long)]
    sha: Option<String>,
    /// A note to add to the reply.
    #[arg(long, allow_hyphen_values = true)]
    note: Option<String>,
    /// Correct a recorded finding: the commit of a fix, or a rejection that
    /// was fixed after all. Replies with the correction.
    #[arg(long)]
    amend: bool,
}

impl Fix {
    /// Marks the finding `id` as fixed.
    async fn record<F: Forge>(&self, ctx: &Ctx<'_, F>, id: FindingId, cwd: &Path) -> Result<Entry> {
        let fix = (self.sha.as_deref(), self.note.as_deref());
        app::fixed(ctx, id, fix, self.amend, cwd).await
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Reject a finding: reply with the reason, resolve the thread, record it.
    Reject {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The finding: the ID of the first comment of its review thread or
        /// of its comment on the conversation, or <id>.<n> for the nth
        /// finding in a review or comment that holds several.
        id: FindingId,
        /// Why the finding is rejected.
        #[arg(
            long,
            allow_hyphen_values = true,
            required_unless_present = "reason_file",
            conflicts_with = "reason_file"
        )]
        reason: Option<String>,
        /// Read the reason from this file.
        #[arg(long, value_name = "FILE")]
        reason_file: Option<PathBuf>,
        /// Replace the reason of a finding recorded as rejected, with a reply
        /// that gives the new one.
        #[arg(long)]
        amend: bool,
    },
    /// Mark a finding as fixed: reply with the commit, resolve the thread,
    /// record it.
    Fixed {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The finding: the ID of the first comment of its review thread or
        /// of its comment on the conversation, or <id>.<n> for the nth
        /// finding in a review or comment that holds several.
        id: FindingId,
        #[command(flatten)]
        fix: Fix,
    },
    /// Record findings that were rejected by hand, without writing to the
    /// pull request.
    Record {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The findings.
        #[arg(required = true)]
        ids: Vec<FindingId>,
        /// The reason. Default for a review thread: your last reply in it.
        #[arg(long, allow_hyphen_values = true)]
        reason: Option<String>,
    },
    /// Find the findings that repeat a rejected one, answer them like it,
    /// resolve and record them.
    Check {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The findings. Default: the open findings of bots that are not
        /// recorded yet.
        ids: Vec<FindingId>,
        /// Only report what would happen; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Show what each bot came to for the head of a pull request, and the
    /// review threads that are open.
    Status {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// Take each part of the pull request that any rlp command read at most
        /// this many seconds ago from the store, without asking GitHub: its state,
        /// review threads, comments, reviews and checks. Older parts are read anew.
        /// What depends on the active bots is worked out from them now.
        #[arg(long, value_name = "SECONDS")]
        max_age: Option<u64>,
    },
    /// Ask the bots for a review of the head of a pull request, the way their
    /// configuration says. Bots that review every push by themselves, have as
    /// many results for the head as their clean streak needs, as many
    /// reviews of the pull request as their `max_reviews`, or were asked since
    /// the head or their latest result are skipped; one asked by comment is
    /// asked again after `request.retry_secs`.
    Request {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The bots to ask, by name. Default: the active bots (see `rlp
        /// bots`), else every bot that took part or is configured as required.
        #[arg(long, value_delimiter = ',')]
        bot: Vec<String>,
        /// Ask the bots even if they were asked for the head already or show
        /// a review under way, for example when a bot never answered. A bot
        /// asked by label is not asked again while it has the label.
        #[arg(long)]
        again: bool,
        /// How many reviews of the pull request a bot gets at most, as
        /// bot=n. Repeatable.
        #[arg(long, value_parser = limit)]
        max_reviews: Vec<(String, u32)>,
        /// Only report what would happen; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Check whether a pull request is ready to merge: it is open, every
    /// required bot is done with its head, no review thread is open, every
    /// check passed, it has no conflict and it is not behind a base branch
    /// that wants it up to date. Exits with 1 if it is not.
    Ready(ReadyCmd),
    /// Merge a pull request if it is ready, and only the head that was
    /// found ready. Prints the lines of `ready`, then `MERGED`, `WOULD_MERGE`
    /// or `NOT_MERGED`. Exits with 1 if it was not merged.
    Merge(MergeArgs),
    /// Watch a pull request until it is ready to merge, closed or the time is
    /// up: answer findings that repeat rejected ones, ask the bots for
    /// reviews if wanted and print a line for each change. Exits with 1 if it
    /// does not get ready.
    Watch(WatchArgs),
    /// Set a commit status of the head of a pull request to its readiness,
    /// for a required status check: success when it is ready, failure when
    /// a bot declined to review it, pending otherwise. Reads the repository
    /// configuration from the base branch and ignores the checks. Waive
    /// labels count only if someone with write access added them.
    Gate(GateArgs),
    /// Manage rules: kinds of findings that are answered the same way on
    /// every pull request. `check` and `watch` answer the findings a rule
    /// covers with its reply.
    #[command(subcommand)]
    Rule(RuleCommand),
    /// Show which bots are active, or switch them on and off. Active bots
    /// are the ones `ready`, `merge` and `watch` wait for and `request` asks
    /// when no `--bot` names them. They come from review-loop.toml in the
    /// git directory of the checkout, else from `ready.bots` of your
    /// configuration. A running `watch` sees a change at its next poll.
    Bots(BotsArgs),
    /// Waive bots for a pull request: add the label `ready.off_label` names
    /// for each and remove the one `ready.on_label` names, so `ready`,
    /// `merge`, `watch` and the gate no longer wait for them, for example
    /// for one that declined to review it. Prints `WAIVED` or, with
    /// `--drop`, `UNWAIVED` and the bot.
    Waive {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The bots, by name.
        #[arg(required = true, value_delimiter = ',')]
        bots: Vec<String>,
        /// Remove the label instead: wait for the bots again.
        #[arg(long)]
        drop: bool,
    },
    /// List the recorded findings of a pull request.
    List {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
    },
    /// List the pull requests that rlp commands worked on in the last 30
    /// days, each with the directory and the agent session that ran them, the
    /// latest first. Commands that only show one, with `--max-age`, don't
    /// count. Doesn't ask GitHub.
    Recent,
    /// Print instructions for coding agents on how to work through the
    /// findings of a pull request with rlp, as Markdown, for example for
    /// AGENTS.md.
    AgentInstructions,
    /// Summarize how the findings of a pull request were handled: its state,
    /// every recorded finding, the open findings of bots that are not
    /// recorded, and how many there are of each.
    Report {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// Take each part of the pull request that any rlp command read at most
        /// this many seconds ago from the store, without asking GitHub.
        #[arg(long, value_name = "SECONDS")]
        max_age: Option<u64>,
    },
    /// Serve the commands as tools of an MCP server on stdin and stdout, for
    /// agents that use MCP instead of the shell.
    Mcp,
    /// Open the overview in the Dock of the window of cmux this runs in: the
    /// pull requests of all its workspaces and of the agent sessions in them,
    /// with their checks, findings and bots.
    Open {
        /// The pull request to show: owner/repo#123, github:owner/repo#123 or
        /// its URL. Default: the one shown last. Fails if it is none of the
        /// window.
        pr: Option<PrRef>,
    },
    /// Serve the overview of a window to the editor or terminal that shows
    /// it: lines of JSON on stdin and stdout, of no use by hand. They may
    /// change with every version.
    #[command(hide = true)]
    Overview(OverviewArgs),
    /// Install or update the plugin for Claude Code, Codex or VS Code that
    /// comes with this rlp.
    #[command(subcommand)]
    Plugin(PluginCommand),
}

/// The arguments of `ready`.
#[derive(Debug, Args)]
pub struct ReadyArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub pr: PrRef,
    /// The required bots, by name. Default: the active bots (see `rlp
    /// bots`), else every bot that took part, unless its configuration says
    /// otherwise.
    #[arg(long, value_delimiter = ',')]
    pub bot: Vec<String>,
    /// How many reviews of the head a bot needs, as bot=n. Repeatable.
    #[arg(long, value_parser = streak)]
    pub clean_streak: Vec<(String, u32)>,
    /// How many reviews of the pull request a bot gets at most, as bot=n.
    /// Repeatable.
    #[arg(long, value_parser = limit)]
    pub max_reviews: Vec<(String, u32)>,
    /// The bots not to wait for, by name, for example one that declined to
    /// review the pull request.
    #[arg(long, value_delimiter = ',')]
    pub waive: Vec<String>,
}

/// The arguments of `ready` alone, not of `merge`, which always asks GitHub.
#[derive(Debug, Args)]
pub struct ReadyCmd {
    #[command(flatten)]
    pub ready: ReadyArgs,
    /// Take each part of the pull request that any rlp command read at most
    /// this many seconds ago from the store, without asking GitHub: its state,
    /// review threads, comments, reviews and checks. Older parts are read anew.
    /// What depends on the active bots is worked out from them now.
    #[arg(long, value_name = "SECONDS")]
    pub max_age: Option<u64>,
}

/// The arguments of `watch`.
#[derive(Debug, Args)]
pub struct WatchArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub pr: PrRef,
    /// The required bots, by name. Default: the active bots (see `rlp
    /// bots`), else every bot that took part, unless its configuration says
    /// otherwise.
    #[arg(long, value_delimiter = ',')]
    pub bot: Vec<String>,
    /// How many reviews of the head a bot needs, as bot=n. Repeatable.
    #[arg(long, value_parser = streak)]
    pub clean_streak: Vec<(String, u32)>,
    /// How many reviews of the pull request a bot gets at most, as bot=n.
    /// Repeatable.
    #[arg(long, value_parser = limit)]
    pub max_reviews: Vec<(String, u32)>,
    /// The bots not to wait for, by name, for example one that declined to
    /// review the pull request.
    #[arg(long, value_delimiter = ',')]
    pub waive: Vec<String>,
    /// The seconds between two polls. Default: `watch.interval_secs`.
    #[arg(long, value_name = "SECS")]
    pub interval: Option<u64>,
    /// Stop after this many seconds. Default: never.
    #[arg(long, value_name = "SECS")]
    pub timeout: Option<u64>,
    /// Ask the bots for a review of each head, like `request`. Default:
    /// `watch.request`.
    #[arg(long)]
    pub request: bool,
    /// Only report what would happen; write nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// How long rlp waits for a CLI of an agent, such as `codex plugin list`,
/// before it gives up instead of hanging with it.
pub const AGENT_TIMEOUT: Duration = Duration::from_mins(2);

/// The pauses before rlp reads from GitHub again what it could not answer
/// for the moment. Together they stay well below the minute that the Claude
/// Code plugin gives a command.
pub const RETRY_PAUSES: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

/// What a command needs from its surroundings.
#[derive(Clone)]
pub struct Env {
    /// The directory the command runs in.
    pub cwd: PathBuf,
    /// The default location of the user configuration.
    pub user_config: Option<PathBuf>,
    /// The GitHub token from the environment.
    pub token: Option<String>,
    /// The token `gate --request` asks the bots with, if it is another one.
    pub request_token: Option<String>,
    /// The session of a coding agent that runs rlp, if one does.
    pub session: Option<Session>,
    /// The workspace of cmux rlp runs in, if it does.
    pub cmux: Option<String>,
    /// The directory rlp writes the plugins for the agents to.
    pub data_dir: Option<PathBuf>,
    /// The `PATH` to find the CLIs of the agents in.
    pub path: OsString,
    /// How long rlp waits for a CLI of an agent before it gives up.
    pub agent_timeout: Duration,
    /// How long rlp waits before each further try of a read that GitHub
    /// could not answer for the moment.
    pub retry_pauses: &'static [Duration],
    /// Whether a newer rlp updates the plugins by itself. Not a development
    /// build: it would replace the plugin in use with unreleased code, under
    /// a version that the release with that version then takes for its own.
    pub heal: bool,
}

// Without the token, which must not end up in logs.
impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env")
            .field("cwd", &self.cwd)
            .field("user_config", &self.user_config)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .field("request_token", &self.request_token.as_ref().map(|_| "***"))
            .field("session", &self.session)
            .field("cmux", &self.cmux)
            .field("data_dir", &self.data_dir)
            .field("path", &self.path)
            .field("agent_timeout", &self.agent_timeout)
            .field("retry_pauses", &self.retry_pauses)
            .field("heal", &self.heal)
            .finish()
    }
}

impl Env {
    /// The environment of the running process.
    pub fn from_system() -> Result<Self> {
        let dirs = ProjectDirs::from("", "", "review-loop");
        Ok(Self {
            cwd: std::env::current_dir().context("can't read the current directory")?,
            user_config: dirs.as_ref().map(|d| d.config_dir().join("config.toml")),
            data_dir: dirs.as_ref().map(|d| d.data_dir().to_path_buf()),
            path: std::env::var_os("PATH").unwrap_or_default(),
            agent_timeout: AGENT_TIMEOUT,
            retry_pauses: &RETRY_PAUSES,
            heal: !cfg!(debug_assertions),
            token: ["GH_TOKEN", "GITHUB_TOKEN"].into_iter().find_map(variable),
            request_token: variable("RLP_REQUEST_TOKEN"),
            session: recent::session(variable),
            cmux: variable("CMUX_WORKSPACE_ID"),
        })
    }
}

/// The environment variable `name`, unless it is empty.
fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|t| !t.is_empty())
}

/// The skill for coding agents, with its front matter.
const SKILL: &str = include_str!("../skills/pr-review-loop/SKILL.md");

/// The instructions of the skill for coding agents, without its front
/// matter, for agents that read Markdown instead of skills.
#[must_use]
pub fn agent_instructions() -> &'static str {
    SKILL
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(SKILL, |(_, body)| body.trim_start())
}

/// Writes `text` to `out` as it is.
fn write_text(text: &str, out: &mut dyn Write) -> Result<()> {
    out.write_all(text.as_bytes()).map_err(Into::into)
}

/// Parses `args` (with the program name first) and runs the command.
///
/// Returns the exit code: 0 on success, 1 if `ready` finds the pull request
/// not ready or `merge` did not merge it, 2 for invalid arguments and errors.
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
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("can't start the runtime")
        .and_then(|runtime| {
            let env = Env::from_system()?;
            runtime.block_on(async {
                crate::plugin::heal_before(&cli, &env).await;
                execute(&cli, &env, &mut io::stdout()).await
            })
        });
    match result {
        Ok(()) => 0,
        Err(err) if err.is::<NotReady>() || err.is::<NotMerged>() => 1,
        Err(err) => {
            eprintln!("rlp: {err:#}");
            2
        }
    }
}

/// Runs the parsed command and writes its output to `out`.
pub async fn execute(cli: &Cli, env: &Env, out: &mut (dyn Write + Send)) -> Result<()> {
    let Some(command) = &cli.command else {
        return write_text(&Cli::command().render_help().to_string(), out);
    };
    let config = if matches!(command, Command::Gate(_)) {
        // Its repository configuration comes from the base branch.
        Config::load_for_gate(user_file(cli.config.as_deref(), env), None)?
    } else {
        load_config(cli.config.as_deref(), env)?
    };
    let store = open_store(&config)?;
    recent::note_command(command, env, &store);
    let (pr, entries) = match command {
        Command::Gate(args) => {
            gate::gate(args, cli, env, (&config, &store), out).await?;
            (&args.pr, None)
        }
        Command::Report { pr, max_age } => {
            report((pr, *max_age), cli.json, env, (&config, &store), out).await?;
            (pr, None)
        }
        Command::Status { pr, max_age } => {
            status((pr, *max_age), cli.json, env, (&config, &store), out).await?;
            (pr, None)
        }
        Command::Ready(args) => {
            ready(args, cli.json, env, (&config, &store), out).await?;
            (&args.ready.pr, None)
        }
        Command::Merge(args) => {
            let forge = github(env, &config, &store).await?;
            let ctx = ctx(&forge, &store, &config, &args.ready.pr);
            merge::merge(args, cli.json, &ctx, out).await?;
            (&args.ready.pr, None)
        }
        Command::Watch(args) => {
            let forge = github(env, &config, &store).await?;
            watch(args, cli.json, &ctx(&forge, &store, &config, &args.pr), out).await?;
            (&args.pr, None)
        }
        Command::Request {
            pr,
            bot,
            again,
            max_reviews,
            dry_run,
        } => {
            let forge = github(env, &config, &store).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            let flags = (*again, *dry_run);
            request(&ctx, (bot, max_reviews), flags, cli.json, out).await?;
            (pr, None)
        }
        Command::Check { pr, ids, dry_run } => {
            let llm = templates::backend(&config.llm)?;
            let forge = github(env, &config, &store).await?;
            let report = app::check(
                &ctx(&forge, &store, &config, pr),
                llm.as_ref(),
                ids,
                *dry_run,
            )
            .await?;
            warn(report.warning.as_deref());
            print_checked(&report.checked, *dry_run, cli.json, out)?;
            (pr, None)
        }
        Command::Reject {
            pr,
            id,
            reason,
            reason_file,
            amend,
        } => {
            let reason = reason_text(reason.as_deref(), reason_file.as_deref())?;
            let forge = github(env, &config, &store).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            let entry = app::reject(&ctx, *id, &reason, *amend).await?;
            (pr, Some(vec![entry]))
        }
        Command::Waive { pr, bots, drop } => {
            waive::waive((pr, bots, *drop), cli.json, env, (&config, &store), out).await?;
            (pr, None)
        }
        Command::Fixed { pr, id, fix } => {
            let forge = github(env, &config, &store).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            (pr, Some(vec![fix.record(&ctx, *id, &env.cwd).await?]))
        }
        Command::Record { pr, ids, reason } => {
            let forge = github(env, &config, &store).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            (pr, Some(app::record(&ctx, ids, reason.as_deref()).await?))
        }
        other => return offline::execute(other, cli, env, (&config, &store), out).await,
    };
    // The commands that record findings print the entries they wrote.
    match entries {
        Some(entries) => print(&store.load(pr)?, Some(&entries), cli.json, out),
        None => Ok(()),
    }
}

/// Runs `rlp request` and prints the bots it asked.
async fn request(
    ctx: &Ctx<'_, Kept<GitHub>>,
    asks: (&[String], &app::ready::PerBot),
    flags: (bool, bool),
    json: bool,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let requests = app::request::request(ctx, asks, flags).await?;
    requests
        .warning
        .iter()
        .chain(&requests.warnings)
        .for_each(|warning| warn(Some(warning)));
    let mut labeled = requests
        .labeled
        .iter()
        .map(|label| labeled_line(label, json));
    labeled.try_for_each(|line| writeln!(out, "{line}"))?;
    print_asked(&requests.asked, json, out)
}

/// The configuration: the file `file`, or the user configuration, and the
/// rules of the repository `env.cwd` is in.
pub(crate) fn load_config(file: Option<&std::path::Path>, env: &Env) -> Result<Config> {
    Config::load(user_file(file, env), &env.cwd)
}

/// The user configuration: the file `file`, or the default one.
fn user_file<'a>(file: Option<&'a std::path::Path>, env: &'a Env) -> UserFile<'a> {
    match file {
        Some(path) => UserFile::Explicit(path),
        None => UserFile::Default(env.user_config.as_deref()),
    }
}

/// How long a value of a pull request is kept in the store without a write.
const STORE_MAX_AGE: std::time::Duration = std::time::Duration::from_hours(30 * 24);

/// How long an answer of GitHub is kept without being of use. It only saves
/// from the rate limit what would be read again, and they take much space.
const ANSWER_MAX_AGE: std::time::Duration = std::time::Duration::from_hours(3 * 24);

/// The store of the configuration, cleared of what no command wrote or used
/// for a while.
pub(crate) fn open_store(config: &Config) -> Result<Store> {
    let store = Store::new(match &config.store.dir {
        Some(dir) => dir.clone(),
        None => store::default_dir()?,
    });
    store.sweep(STORE_MAX_AGE, ANSWER_MAX_AGE);
    Ok(store)
}

/// The reason of `reject`: `reason`, or the content of `file`.
fn reason_text(reason: Option<&str>, file: Option<&std::path::Path>) -> Result<String> {
    match file {
        Some(file) => {
            std::fs::read_to_string(file).with_context(|| format!("can't read {}", file.display()))
        }
        None => Ok(reason.unwrap_or_default().to_owned()),
    }
}

/// Prints whether a pull request is ready; fails with [`NotReady`] if it is
/// not.
async fn ready(
    cmd: &ReadyCmd,
    json: bool,
    env: &Env,
    (config, store): (&Config, &Store),
    out: &mut dyn Write,
) -> Result<()> {
    let args = &cmd.ready;
    let forge = github(env, config, store)
        .await?
        .max_age(seconds(cmd.max_age));
    let ctx = &ctx(&forge, store, config, &args.pr);
    let options = app::ready::Options {
        bots: &args.bot,
        clean_streak: &args.clean_streak,
        max_reviews: &args.max_reviews,
        waive: &args.waive,
        ..Default::default()
    };
    let readiness = app::ready::ready(ctx, &options).await?;
    let stamp = json.then(|| store.stamp(&args.pr));
    print_readiness(&readiness, stamp.as_deref(), out)?;
    if readiness.ready {
        Ok(())
    } else {
        Err(NotReady.into())
    }
}

/// Runs `status`: the forge takes parts younger than `max_age` from the store.
async fn status(
    (pr, max_age): (&PrRef, Option<u64>),
    json: bool,
    env: &Env,
    (config, store): (&Config, &Store),
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let forge = github(env, config, store).await?.max_age(seconds(max_age));
    let status = app::status::status(&ctx(&forge, store, config, pr)).await?;
    warn(status.warning.as_deref());
    print_status(&status, json, out)
}

async fn report(
    (pr, max_age): (&PrRef, Option<u64>),
    json: bool,
    env: &Env,
    (config, store): (&Config, &Store),
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let forge = github(env, config, store).await?.max_age(seconds(max_age));
    let report = app::report::report(&ctx(&forge, store, config, pr)).await?;
    print_report(pr, &report, json, out)
}

/// A `--max-age` in seconds as a duration.
pub(crate) fn seconds(max_age: Option<u64>) -> Option<std::time::Duration> {
    max_age.map(std::time::Duration::from_secs)
}

/// Watches a pull request until it is ready; fails with [`NotReady`] if it
/// does not get there.
async fn watch(
    args: &WatchArgs,
    json: bool,
    ctx: &Ctx<'_, Hub>,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let config = ctx.config;
    let llm = templates::backend(&config.llm)?;
    let options = app::watch::Options {
        ready: app::ready::Options {
            bots: &args.bot,
            clean_streak: &args.clean_streak,
            max_reviews: &args.max_reviews,
            waive: &args.waive,
            ..Default::default()
        },
        interval: Duration::from_secs(args.interval.unwrap_or(config.watch.interval_secs)),
        settle_interval: Duration::from_secs(config.watch.settle_interval_secs),
        events: config.watch.events,
        timeout: args.timeout.map(Duration::from_secs),
        request: args.request || config.watch.request,
        dry_run: args.dry_run,
    };
    let mut emit = |event: &Event| print_event(event, json, &mut *out);
    match app::watch::watch(ctx, llm.as_ref(), &options, &mut emit).await? {
        End::Ready => Ok(()),
        End::Declined | End::Closed | End::Timeout | End::Paused => Err(NotReady.into()),
    }
}

/// GitHub, with what is read from it kept in the store.
pub(crate) type Hub = Kept<GitHub>;

pub(crate) fn ctx<'a>(
    forge: &'a Hub,
    store: &'a Store,
    config: &'a Config,
    pr: &'a PrRef,
) -> Ctx<'a, Hub> {
    Ctx {
        forge,
        store,
        config,
        pr,
    }
}

/// GitHub, keeping what is read in `store`.
pub(crate) async fn github(env: &Env, config: &Config, store: &Store) -> Result<Hub> {
    let token = token(env, &config.forge.github.token_command).await?;
    github_as(token, env, config, store)
}

/// GitHub with `token`, keeping what is read in `store`.
pub(crate) fn github_as(token: String, env: &Env, config: &Config, store: &Store) -> Result<Hub> {
    let forge = GitHub::new(&config.forge.github.api_url, token)?
        .listening_through(config.forge.github.events_command.clone())
        .keeping(store.clone())
        .retrying(env.retry_pauses);
    Ok(Kept::new(forge, store.clone()))
}

/// The GitHub token: from the environment, or printed by `command`.
pub async fn token(env: &Env, command: &[String]) -> Result<String> {
    if let Some(token) = &env.token {
        return Ok(token.clone());
    }
    let hint = "set GH_TOKEN, or log in with `gh auth login`";
    let Some((program, args)) = command.split_first() else {
        bail!("no GitHub token: {hint}");
    };
    let output = tokio::process::Command::new(program)
        .args(args)
        .current_dir(&env.cwd)
        .output()
        .await
        .with_context(|| format!("can't run {program} for a GitHub token: {hint}"))?;
    let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || token.is_empty() {
        bail!("{program} printed no GitHub token: {hint}");
    }
    Ok(token)
}

/// Prints `shown`, by default every entry; `all` are the entries of the pull
/// request, which a repeat is described with.
fn print(all: &[Entry], shown: Option<&[Entry]>, json: bool, out: &mut dyn Write) -> Result<()> {
    for entry in shown.unwrap_or(all) {
        if json {
            writeln!(out, "{}", serde_json::to_string(entry)?)?;
        } else {
            writeln!(out, "{}", describe(all, entry))?;
        }
    }
    Ok(())
}

/// Prints the verdicts of `check`.
fn print_checked(
    checked: &[Checked],
    dry_run: bool,
    json: bool,
    out: &mut dyn Write,
) -> Result<()> {
    for checked in checked {
        let verdict = verdict(checked, dry_run);
        if json {
            let line = Verdict::new(checked, dry_run);
            writeln!(out, "{}", serde_json::to_string(&line)?)?;
            continue;
        }
        writeln!(out, "{}", checked_line(verdict, checked))?;
    }
    Ok(())
}

/// What `check` came to for a finding, as the JSON of `check` shows it.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Verdict<'a> {
    verdict: String,
    #[serde(flatten)]
    checked: &'a Checked,
}

impl<'a> Verdict<'a> {
    pub(crate) fn new(checked: &'a Checked, dry_run: bool) -> Self {
        Self {
            verdict: verdict(checked, dry_run).to_lowercase(),
            checked,
        }
    }
}

/// What `check` came to for `checked`.
fn verdict(checked: &Checked, dry_run: bool) -> &'static str {
    match (checked.rule.is_some(), checked.same_as.is_some(), dry_run) {
        (true, _, false) => "RULE",
        (true, _, true) => "WOULD_RULE",
        (false, true, false) => "REPEAT",
        (false, true, true) => "WOULD_REPEAT",
        (false, false, _) => "NEW",
    }
}

/// A line about a finding that `check` looked at.
fn checked_line(verdict: &str, checked: &Checked) -> String {
    let head = format!(
        "{verdict} {} {}",
        checked.id,
        location(checked.path.as_deref(), checked.line)
    );
    let reason = checked.reason.as_deref().unwrap_or_default();
    let text = match (&checked.rule, &checked.same_as) {
        (Some(rule), _) => format!("{head} rule {rule}: {reason}"),
        (None, Some(same_as)) => format!("{head} same as {same_as}: {reason}"),
        (None, None) => head,
    };
    one_line(&text)
}

/// Prints `warning` to stderr, if there is one.
fn warn(warning: Option<&str>) {
    if let Some(warning) = warning {
        eprintln!("rlp: warning: {}", one_line(warning));
    }
}

/// Prints the status of a pull request: its head, then a line per bot and
/// per open thread.
fn print_status(status: &Status, json: bool, out: &mut dyn Write) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(status)?)?;
        return Ok(());
    }
    writeln!(out, "HEAD {}", one_line(&status.head))?;
    for bot in &status.bots {
        let url = bot.url.as_deref().unwrap_or("-");
        let text = format!("BOT {} {} {url}", bot.bot, bot.state.as_str());
        writeln!(out, "{}", one_line(&text))?;
    }
    print_open(&status.open_threads, out)
}

/// Prints the report of `pr`.
fn print_report(pr: &PrRef, report: &Report, json: bool, out: &mut dyn Write) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(report)?)?;
        return Ok(());
    }
    let url = report.url.clone().unwrap_or_else(|| pr.to_string());
    let merged = report.merged.as_deref().unwrap_or_default();
    let head = format!("PR {url} {} {merged}", report.state);
    writeln!(out, "{}", one_line(&head))?;
    print(&report.entries, None, false, out)?;
    for open in &report.open {
        let text = format!(
            "OPEN {} {} {} {}",
            open.id,
            open.bot.as_deref().unwrap_or("-"),
            location(open.path.as_deref(), open.line),
            open.url
        );
        writeln!(out, "{}", one_line(&text))?;
    }
    let forks = report.forks.iter().map(|bot| format!("{bot} fork"));
    let all = report.waiver.iter().map(|waiver| format!("all {waiver}"));
    for what in report.waived.iter().cloned().chain(forks).chain(all) {
        writeln!(out, "{}", one_line(&format!("WAIVED {what}")))?;
    }
    let c = &report.counts;
    writeln!(
        out,
        "TOTAL {} fixed, {} rejected, {} repeat, {} rule, {} open",
        c.fixed, c.rejected, c.repeat, c.rule, c.open
    )
    .map_err(Into::into)
}

/// Prints a line per open review thread.
fn print_open(threads: &[OpenThread], out: &mut dyn Write) -> Result<()> {
    for thread in threads {
        writeln!(out, "{}", thread_line("OPEN", thread))?;
    }
    Ok(())
}

fn thread_line(what: &str, thread: &OpenThread) -> String {
    let who = thread
        .bot
        .as_deref()
        .or(thread.author.as_deref())
        .unwrap_or("-");
    one_line(&format!(
        "{what} {} {who} {} {}",
        thread.id,
        location(thread.path.as_deref(), thread.line),
        thread.url
    ))
}

/// The pull request is not ready to merge; `ready` printed why.
#[derive(Debug)]
pub struct NotReady;

impl std::fmt::Display for NotReady {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the pull request is not ready")
    }
}

impl std::error::Error for NotReady {}

/// Prints whether a pull request is ready: its head, a line per warning
/// about the bots chosen, a line per required bot, per open thread and per
/// check that did not pass, `CONFLICT` and `CLOSED` if they apply, then
/// `READY` or `NOT_READY`. With the `stamp` of the pull request, it prints
/// JSON instead, with the stamp in it: where to look whether what rlp keeps of the pull request changed.
fn print_readiness(readiness: &Readiness, stamp: Option<&Path>, out: &mut dyn Write) -> Result<()> {
    if let Some(stamp) = stamp {
        let mut value = serde_json::to_value(readiness)?;
        value["stamp"] = stamp.display().to_string().into();
        writeln!(out, "{value}")?;
        return Ok(());
    }
    writeln!(out, "HEAD {}", one_line(&readiness.head))?;
    let warnings = readiness
        .warnings
        .iter()
        .map(|w| one_line(&format!("WARNING {w}")));
    let bots = readiness.bots.iter().map(bot_line);
    warnings
        .chain(bots)
        .try_for_each(|line| writeln!(out, "{line}"))?;
    print_open(&readiness.open_threads, out)?;
    for check in &readiness.checks {
        writeln!(out, "{}", check_line(check))?;
    }
    let flags = [
        (readiness.conflict, "CONFLICT"),
        (readiness.behind, behind_word(readiness.updating)),
        (readiness.closed, "CLOSED"),
    ];
    for (_, word) in flags.iter().filter(|(set, _)| *set) {
        writeln!(out, "{word}")?;
    }
    let verdict = if readiness.ready {
        "READY"
    } else {
        "NOT_READY"
    };
    writeln!(out, "{verdict}")?;
    Ok(())
}

fn bot_line(bot: &BotReady) -> String {
    let limit = match bot.reviews.zip(bot.max_reviews) {
        Some((reviews, max)) => format!(" max_reviews {reviews}/{max}"),
        None => String::new(),
    };
    one_line(&format!(
        "BOT {} {} {} {}/{} {}{limit}",
        bot.bot,
        match (bot.waived, bot.ready) {
            (true, _) => "waived",
            (false, true) => "ready",
            (false, false) => "waiting",
        },
        bot.state.as_str(),
        bot.passes,
        bot.needed,
        bot.url.as_deref().unwrap_or("-")
    ))
}

fn check_line(check: &Check) -> String {
    one_line(&format!(
        "CHECK {} {} {}",
        check.state.as_str(),
        check.name,
        check.url.as_deref().unwrap_or("-")
    ))
}

/// Prints a line about something `watch` saw change.
fn print_event(event: &Event, json: bool, out: &mut dyn Write) -> Result<()> {
    let line = match event {
        _ if json => serde_json::to_string(event)?,
        Event::Head { sha } => one_line(&format!("HEAD {sha}")),
        Event::Finding(checked) => format!(
            "{} {}",
            checked_line("FINDING", checked),
            one_line(&checked.url)
        ),
        Event::Repeat(checked) => checked_line("REPEAT", checked),
        Event::WouldRepeat(checked) => checked_line("WOULD_REPEAT", checked),
        Event::Rule(checked) => checked_line("RULE", checked),
        Event::WouldRule(checked) => checked_line("WOULD_RULE", checked),
        Event::Requested { bot, detail } => one_line(&format!("REQUESTED {bot} {detail}")),
        Event::WouldRequest { bot, detail } => one_line(&format!("WOULD_REQUEST {bot} {detail}")),
        Event::Labeled { label } => one_line(&format!("LABELED {label}")),
        Event::WouldLabel { label } => one_line(&format!("WOULD_LABEL {label}")),
        Event::Bot(bot) => bot_line(bot),
        Event::Thread(thread) => thread_line("THREAD", thread),
        Event::Check(check) => check_line(check),
        Event::Warning { message } => one_line(&format!("WARNING {message}")),
        Event::Error { message } => one_line(&format!("ERROR {message}")),
        Event::Limited { message, .. } => one_line(&format!("LIMITED {message}")),
        Event::Declined { bot, url } => {
            one_line(&format!("DECLINED {bot} {}", url.as_deref().unwrap_or("-")))
        }
        Event::Conflict => "CONFLICT".to_owned(),
        Event::Behind { updating } => behind_word(*updating).to_owned(),
        Event::Ready => "READY".to_owned(),
        Event::Closed => "CLOSED".to_owned(),
        Event::Timeout => "TIMEOUT".to_owned(),
    };
    writeln!(out, "{line}")?;
    out.flush()?;
    Ok(())
}

/// Prints a line per bot that `request` looked at.
/// The line about a label `request` added, as JSON if `json`.
fn labeled_line(label: &str, json: bool) -> String {
    if json {
        return serde_json::json!({ "labeled": label }).to_string();
    }
    one_line(&format!("LABELED {label}"))
}

fn print_asked(asked: &[Asked], json: bool, out: &mut dyn Write) -> Result<()> {
    for asked in asked {
        if json {
            writeln!(out, "{}", serde_json::to_string(asked)?)?;
        } else {
            let text = format!("{} {} {}", asked.result.as_str(), asked.bot, asked.detail);
            writeln!(out, "{}", one_line(&text))?;
        }
    }
    Ok(())
}

fn location(path: Option<&str>, line: Option<u64>) -> String {
    match (path, line) {
        (Some(path), Some(line)) => format!("{path}:{line}"),
        (Some(path), None) => path.to_owned(),
        (None, _) => "-".to_owned(),
    }
}

/// One line of text about an entry.
fn describe(entries: &[Entry], entry: &Entry) -> String {
    one_line(&describe_raw(entries, entry))
}

fn describe_raw(entries: &[Entry], entry: &Entry) -> String {
    let location = location(entry.path.as_deref(), entry.line);
    let reason = |e: &Entry| e.reason.clone().unwrap_or_default();
    let head = format!("{} {location}", entry.id);
    if let (Kind::Rejected, Some(rule)) = (entry.kind, &entry.rule) {
        return format!("RULE {head} rule {rule}: {}", reason(entry));
    }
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

    #[tokio::test]
    async fn uses_the_default_locations() {
        let dir = tempfile::TempDir::new().unwrap();
        let env = Env {
            cwd: dir.path().to_path_buf(),
            user_config: Some(dir.path().join("config.toml")),
            token: None,
            request_token: None,
            session: None,
            cmux: None,
            data_dir: None,
            path: OsString::new(),
            agent_timeout: AGENT_TIMEOUT,
            retry_pauses: &RETRY_PAUSES,
            heal: !cfg!(debug_assertions),
        };
        // No user configuration: the store is in its default directory, which
        // has no records of this pull request.
        let cli = Cli::try_parse_from(["rlp", "list", "octo/never-recorded-by-tests#1"]).unwrap();
        let mut out = Vec::new();
        execute(&cli, &env, &mut out).await.unwrap();
        assert_eq!(out, b"");
    }

    fn env(token: Option<&str>) -> Env {
        Env {
            cwd: PathBuf::from("."),
            user_config: None,
            token: token.map(str::to_owned),
            request_token: None,
            session: None,
            cmux: None,
            data_dir: None,
            path: OsString::new(),
            agent_timeout: AGENT_TIMEOUT,
            retry_pauses: &RETRY_PAUSES,
            heal: !cfg!(debug_assertions),
        }
    }

    fn command(args: &[&str]) -> Vec<String> {
        args.iter().map(|&a| a.to_owned()).collect()
    }

    #[test]
    fn debug_hides_the_token() {
        let env = format!("{:?}", env(Some("secret")));
        assert!(env.contains(r#"token: Some("***")"#) && !env.contains("secret"));
        let github = GitHub::new("https://api.github.com", "secret".into()).unwrap();
        assert_eq!(
            format!("{github:?}"),
            r#"GitHub { api_url: "https://api.github.com", .. }"#
        );
    }

    #[test]
    fn takes_texts_that_start_with_a_hyphen() {
        let text = "--max-age comes later";
        let parse = |args: &[&str]| Cli::try_parse_from(["rlp"].iter().chain(args)).unwrap();
        let cli = parse(&["reject", "o/r#1", "2", "--reason", text]);
        assert!(
            matches!(&cli.command, Some(Command::Reject { reason: Some(r), .. }) if r == text),
            "{cli:?}"
        );
        parse(&["fixed", "o/r#1", "2", "--note", text]);
        parse(&["record", "o/r#1", "2", "--reason", text]);
        parse(&["merge", "o/r#1", "--subject", text]);
        parse(&[
            "rule",
            "add",
            "x",
            "--description",
            text,
            "--reply",
            text,
            "--example",
            text,
        ]);
        parse(&[
            "rule",
            "promote",
            "o/r#1",
            "2",
            "x",
            "--description",
            text,
            "--reply",
            text,
        ]);
    }

    #[tokio::test]
    async fn finds_the_token() {
        let hint = "set GH_TOKEN, or log in with `gh auth login`";
        let printf = command(&["printf", " tok\\n"]);
        assert_eq!(token(&env(Some("env")), &printf).await.unwrap(), "env");
        assert_eq!(token(&env(None), &printf).await.unwrap(), "tok");
        // It runs where the command does, as it may depend on the checkout.
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("token"), "here").unwrap();
        let there = Env {
            cwd: dir.path().to_path_buf(),
            ..env(None)
        };
        let cat = command(&["cat", "token"]);
        assert_eq!(token(&there, &cat).await.unwrap(), "here");
        let err = |r: Result<String>| format!("{:#}", r.unwrap_err());
        assert_eq!(
            err(token(&env(None), &[]).await),
            format!("no GitHub token: {hint}")
        );
        assert_eq!(
            err(token(&env(None), &command(&["false"])).await),
            format!("false printed no GitHub token: {hint}")
        );
        assert_eq!(
            err(token(&env(None), &command(&["true"])).await),
            format!("true printed no GitHub token: {hint}")
        );
        assert!(
            err(token(&env(None), &command(&["/no/such/program"])).await).starts_with(&format!(
                "can't run /no/such/program for a GitHub token: {hint}: "
            ))
        );
    }
}
