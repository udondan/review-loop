//! Command line parsing and output.

pub(crate) mod rule;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, CommandFactory, Parser, Subcommand};
use directories::ProjectDirs;

use crate::app::ready::{BotReady, Readiness};
use crate::app::report::Report;
use crate::app::request::Asked;
use crate::app::status::{OpenThread, Status};
use crate::app::watch::{End, Event};
use crate::app::{self, Checked, Ctx, FindingId};
use crate::config::{Config, REPO_FILE, UserFile};
use crate::forge::github::GitHub;
use crate::forge::{Check, Forge};
use crate::matcher::templates;
use crate::pr_ref::PrRef;
use crate::store::{self, Entry, Kind, Store};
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
            required_unless_present = "reason_file",
            conflicts_with = "reason_file"
        )]
        reason: Option<String>,
        /// Read the reason from this file.
        #[arg(long, value_name = "FILE")]
        reason_file: Option<PathBuf>,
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
        /// The commit with the fix. Default: the head of the pull request.
        #[arg(long)]
        sha: Option<String>,
        /// A note to add to the reply.
        #[arg(long)]
        note: Option<String>,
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
        #[arg(long)]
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
    },
    /// Ask the bots for a review of the head of a pull request, the way their
    /// configuration says. Bots that review every push by themselves, have a
    /// result for the head or were asked since are skipped.
    Request {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
        /// The bots to ask, by name. Default: every bot that took part or is
        /// configured as required.
        #[arg(long, value_delimiter = ',')]
        bot: Vec<String>,
        /// Only report what would happen; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Check whether a pull request is ready to merge: every required bot is
    /// done with its head, no review thread is open and every check passed.
    /// Exits with 1 if it is not.
    Ready(ReadyArgs),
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
    /// List the recorded findings of a pull request.
    List {
        /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
        pr: PrRef,
    },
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
    },
    /// Serve the commands as tools of an MCP server on stdin and stdout, for
    /// agents that use MCP instead of the shell.
    Mcp,
}

/// The arguments of `ready`.
#[derive(Debug, Args)]
pub struct ReadyArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub pr: PrRef,
    /// The required bots, by name. Default: every bot that took part,
    /// unless its configuration says otherwise.
    #[arg(long, value_delimiter = ',')]
    pub bot: Vec<String>,
    /// How many reviews of the head a bot needs, as bot=n. Repeatable.
    #[arg(long, value_parser = streak)]
    pub clean_streak: Vec<(String, u32)>,
    /// The bots not to wait for, by name, for example one that declined to
    /// review the pull request.
    #[arg(long, value_delimiter = ',')]
    pub waive: Vec<String>,
}

/// The arguments of `gate`.
#[derive(Debug, Args)]
pub struct GateArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub pr: PrRef,
    /// The required bots, by name. Default: every bot that took part,
    /// unless its configuration says otherwise.
    #[arg(long, value_delimiter = ',')]
    pub bot: Vec<String>,
    /// How many reviews of the head a bot needs, as bot=n. Repeatable.
    #[arg(long, value_parser = streak)]
    pub clean_streak: Vec<(String, u32)>,
    /// The bots not to wait for, by name.
    #[arg(long, value_delimiter = ',')]
    pub waive: Vec<String>,
    /// The context of the status; `{base}` is the base branch.
    #[arg(long, default_value = app::gate::DEFAULT_CONTEXT)]
    pub context: String,
    /// The link of the status, for example to the workflow run.
    #[arg(long)]
    pub target_url: Option<String>,
    /// Only print what the status would be; write nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// The arguments of `watch`.
#[derive(Debug, Args)]
pub struct WatchArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub pr: PrRef,
    /// The required bots, by name. Default: every bot that took part,
    /// unless its configuration says otherwise.
    #[arg(long, value_delimiter = ',')]
    pub bot: Vec<String>,
    /// How many reviews of the head a bot needs, as bot=n. Repeatable.
    #[arg(long, value_parser = streak)]
    pub clean_streak: Vec<(String, u32)>,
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

/// What a command needs from its surroundings.
#[derive(Clone)]
pub struct Env {
    /// The directory the command runs in.
    pub cwd: PathBuf,
    /// The default location of the user configuration.
    pub user_config: Option<PathBuf>,
    /// The GitHub token from the environment.
    pub token: Option<String>,
}

// Without the token, which must not end up in logs.
impl std::fmt::Debug for Env {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Env")
            .field("cwd", &self.cwd)
            .field("user_config", &self.user_config)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .finish()
    }
}

impl Env {
    /// The environment of the running process.
    pub fn from_system() -> Result<Self> {
        Ok(Self {
            cwd: std::env::current_dir().context("can't read the current directory")?,
            user_config: ProjectDirs::from("", "", "review-loop")
                .map(|dirs| dirs.config_dir().join("config.toml")),
            token: ["GH_TOKEN", "GITHUB_TOKEN"]
                .into_iter()
                .find_map(|name| std::env::var(name).ok().filter(|t| !t.is_empty())),
        })
    }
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
/// not ready, 2 for invalid arguments and errors.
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
            runtime.block_on(execute(&cli, &env, &mut io::stdout()))
        });
    match result {
        Ok(()) => 0,
        Err(err) if err.is::<NotReady>() => 1,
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
    let (pr, entries) = match command {
        Command::Gate(args) => {
            gate(args, cli, env, (&config, &store), out).await?;
            (&args.pr, None)
        }
        Command::Mcp => return crate::mcp::serve(cli.config.clone(), env.clone()).await,
        Command::List { pr } => return print(&store.load(pr)?, None, cli.json, out),
        Command::Rule(command) => return rule::execute(command, &config, &store, cli.json, out),
        Command::AgentInstructions => return write_text(agent_instructions(), out),
        Command::Report { pr } => {
            let forge = github(env, &config).await?;
            let report = app::report::report(&ctx(&forge, &store, &config, pr)).await?;
            print_report(pr, &report, cli.json, out)?;
            (pr, None)
        }
        Command::Status { pr } => {
            let forge = github(env, &config).await?;
            let status = app::status::status(&ctx(&forge, &store, &config, pr)).await?;
            warn(status.warning.as_deref());
            print_status(&status, cli.json, out)?;
            (pr, None)
        }
        Command::Ready(args) => {
            let forge = github(env, &config).await?;
            ready(args, cli.json, &ctx(&forge, &store, &config, &args.pr), out).await?;
            (&args.pr, None)
        }
        Command::Watch(args) => {
            let forge = github(env, &config).await?;
            watch(args, cli.json, &ctx(&forge, &store, &config, &args.pr), out).await?;
            (&args.pr, None)
        }
        Command::Request { pr, bot, dry_run } => {
            let forge = github(env, &config).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            let requests = app::request::request(&ctx, bot, *dry_run).await?;
            warn(requests.warning.as_deref());
            print_asked(&requests.asked, cli.json, out)?;
            (pr, None)
        }
        Command::Check { pr, ids, dry_run } => {
            let llm = templates::backend(&config.llm)?;
            let forge = github(env, &config).await?;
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
        } => {
            let reason = reason_text(reason.as_deref(), reason_file.as_deref())?;
            let forge = github(env, &config).await?;
            let entry = app::reject(&ctx(&forge, &store, &config, pr), *id, &reason).await?;
            (pr, Some(vec![entry]))
        }
        Command::Fixed { pr, id, sha, note } => {
            let forge = github(env, &config).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            let entry = app::fixed(&ctx, *id, sha.as_deref(), note.as_deref()).await?;
            (pr, Some(vec![entry]))
        }
        Command::Record { pr, ids, reason } => {
            let forge = github(env, &config).await?;
            let ctx = ctx(&forge, &store, &config, pr);
            (pr, Some(app::record(&ctx, ids, reason.as_deref()).await?))
        }
    };
    // The commands that record findings print the entries they wrote.
    match entries {
        Some(entries) => print(&store.load(pr)?, Some(&entries), cli.json, out),
        None => Ok(()),
    }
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

/// Sets the status of the gate. The configuration of the repository comes
/// from its base branch, never from the pull request or the checkout.
async fn gate(
    args: &GateArgs,
    cli: &Cli,
    env: &Env,
    (user_config, store): (&Config, &Store),
    out: &mut dyn Write,
) -> Result<()> {
    let forge = github(env, user_config).await?;
    let base = forge.pull(&args.pr).await?.base;
    let text = forge.file_at(&args.pr, REPO_FILE, &base).await?;
    let user = user_file(cli.config.as_deref(), env);
    let config = Config::load_for_gate(user, text.as_deref().map(|t| (base.as_str(), t)))?;
    let options = app::gate::Options {
        ready: app::ready::Options {
            bots: &args.bot,
            clean_streak: &args.clean_streak,
            waive: &args.waive,
            ..Default::default()
        },
        context: &args.context,
        target_url: args.target_url.as_deref(),
        dry_run: args.dry_run,
    };
    let gate = app::gate::gate(&ctx(&forge, store, &config, &args.pr), &options).await?;
    if cli.json {
        writeln!(out, "{}", serde_json::to_string(&gate)?)?;
        return Ok(());
    }
    if let Some(readiness) = &gate.readiness {
        print_readiness(readiness, false, out)?;
    }
    let line = match &gate.status {
        Some(status) => format!(
            "GATE {} {} {} {}",
            status.state.as_str(),
            gate.outcome.as_str(),
            status.context,
            status.description
        ),
        None => format!("GATE - {} {}", gate.outcome.as_str(), gate.sha),
    };
    writeln!(out, "{}", one_line(&line))?;
    Ok(())
}

/// The store of the configuration.
pub(crate) fn open_store(config: &Config) -> Result<Store> {
    Ok(Store::new(match &config.store.dir {
        Some(dir) => dir.clone(),
        None => store::default_dir()?,
    }))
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
    args: &ReadyArgs,
    json: bool,
    ctx: &Ctx<'_, GitHub>,
    out: &mut dyn Write,
) -> Result<()> {
    let options = app::ready::Options {
        bots: &args.bot,
        clean_streak: &args.clean_streak,
        waive: &args.waive,
        ..Default::default()
    };
    let readiness = app::ready::ready(ctx, &options).await?;
    print_readiness(&readiness, json, out)?;
    if readiness.ready {
        Ok(())
    } else {
        Err(NotReady.into())
    }
}

/// Watches a pull request until it is ready; fails with [`NotReady`] if it
/// does not get there.
async fn watch(
    args: &WatchArgs,
    json: bool,
    ctx: &Ctx<'_, GitHub>,
    out: &mut (dyn Write + Send),
) -> Result<()> {
    let config = ctx.config;
    let llm = templates::backend(&config.llm)?;
    let options = app::watch::Options {
        ready: app::ready::Options {
            bots: &args.bot,
            clean_streak: &args.clean_streak,
            waive: &args.waive,
            ..Default::default()
        },
        interval: Duration::from_secs(args.interval.unwrap_or(config.watch.interval_secs)),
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

pub(crate) fn ctx<'a>(
    forge: &'a GitHub,
    store: &'a Store,
    config: &'a Config,
    pr: &'a PrRef,
) -> Ctx<'a, GitHub> {
    Ctx {
        forge,
        store,
        config,
        pr,
    }
}

pub(crate) async fn github(env: &Env, config: &Config) -> Result<GitHub> {
    let github = &config.forge.github;
    GitHub::new(&github.api_url, token(env, &github.token_command).await?)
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
    for bot in &report.waived {
        writeln!(out, "{}", one_line(&format!("WAIVED {bot}")))?;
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

/// Parses `bot=n`.
fn streak(text: &str) -> Result<(String, u32), String> {
    let (bot, n) = text
        .split_once('=')
        .ok_or_else(|| format!("expected bot=n, got {text:?}"))?;
    let n = n.parse().map_err(|_| format!("not a count: {n:?}"))?;
    Ok((bot.to_owned(), n))
}

/// Prints whether a pull request is ready: its head, a line per required
/// bot, per open thread and per check that did not pass, then `READY` or
/// `NOT_READY`.
fn print_readiness(readiness: &Readiness, json: bool, out: &mut dyn Write) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(readiness)?)?;
        return Ok(());
    }
    writeln!(out, "HEAD {}", one_line(&readiness.head))?;
    for bot in &readiness.bots {
        writeln!(out, "{}", bot_line(bot))?;
    }
    print_open(&readiness.open_threads, out)?;
    for check in &readiness.checks {
        writeln!(out, "{}", check_line(check))?;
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
    one_line(&format!(
        "BOT {} {} {} {}/{} {}",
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
        Event::Bot(bot) => bot_line(bot),
        Event::Thread(thread) => thread_line("THREAD", thread),
        Event::Check(check) => check_line(check),
        Event::Warning { message } => one_line(&format!("WARNING {message}")),
        Event::Error { message } => one_line(&format!("ERROR {message}")),
        Event::Declined { bot, url } => {
            one_line(&format!("DECLINED {bot} {}", url.as_deref().unwrap_or("-")))
        }
        Event::Ready => "READY".to_owned(),
        Event::Closed => "CLOSED".to_owned(),
        Event::Timeout => "TIMEOUT".to_owned(),
    };
    writeln!(out, "{line}")?;
    out.flush()?;
    Ok(())
}

/// Prints a line per bot that `request` looked at.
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

/// `text` on one line. Texts come from pull requests, so line breaks and
/// control characters can't get through to the terminal.
fn one_line(text: &str) -> String {
    text.split_whitespace()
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

    #[tokio::test]
    async fn finds_the_token() {
        let hint = "set GH_TOKEN, or log in with `gh auth login`";
        let printf = command(&["printf", " tok\\n"]);
        assert_eq!(token(&env(Some("env")), &printf).await.unwrap(), "env");
        assert_eq!(token(&env(None), &printf).await.unwrap(), "tok");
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
