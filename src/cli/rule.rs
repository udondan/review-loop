//! `rlp rule`: the rules that `check` and `watch` answer findings with.

use std::io::Write;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};

use super::one_line;
use crate::app::FindingId;
use crate::config::Config;
use crate::pr_ref::PrRef;
use crate::rules::{Rule, Scope, Scoped};
use crate::store::{self, Kind, Store};

#[derive(Debug, Subcommand)]
pub enum RuleCommand {
    /// Add a rule.
    Add {
        /// The ID of the rule: letters, digits, '-', '_' and '.'.
        id: String,
        /// What the findings the rule covers are about.
        #[arg(long, allow_hyphen_values = true)]
        description: String,
        /// What they are answered with.
        #[arg(long, allow_hyphen_values = true)]
        reply: String,
        /// A finding the rule covers. One with the same text matches without
        /// asking the language model.
        #[arg(long, allow_hyphen_values = true)]
        example: Option<String>,
        #[command(flatten)]
        only: Only,
        #[command(flatten)]
        to: Target,
    },
    /// Turn a rejected finding into a rule. By default, the rule covers
    /// findings of the same bot and answers them with the reason.
    Promote(PromoteArgs),
    /// List the rules: yours, then those of the repository.
    List,
    /// Remove a rule.
    Rm {
        /// The ID of the rule.
        id: String,
        #[command(flatten)]
        to: Target,
    },
}

/// The arguments of `rule promote`.
#[derive(Debug, Args)]
pub struct PromoteArgs {
    /// The pull request: owner/repo#123, github:owner/repo#123 or its URL.
    pub(crate) pr: PrRef,
    /// The rejected finding.
    pub(crate) finding: FindingId,
    /// The ID of the rule: letters, digits, '-', '_' and '.'.
    pub(crate) id: String,
    /// What the findings the rule covers are about. Default: the reason.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) description: Option<String>,
    /// What they are answered with. Default: the reason.
    #[arg(long, allow_hyphen_values = true)]
    pub(crate) reply: Option<String>,
    /// Cover the findings of every bot.
    #[arg(long, conflicts_with = "bot")]
    pub(crate) any_bot: bool,
    #[command(flatten)]
    pub(crate) only: Only,
    #[command(flatten)]
    pub(crate) to: Target,
}

/// Which findings a rule covers.
#[derive(Debug, Args)]
pub struct Only {
    /// Only findings of this bot.
    #[arg(long)]
    pub(crate) bot: Option<String>,
    /// Only findings in files that match this glob, like 'tests/**' or
    /// '*.md'.
    #[arg(long)]
    pub(crate) path: Option<String>,
}

/// Which rules file a command changes.
#[derive(Debug, Args)]
pub struct Target {
    /// Change the rules of the repository (.github/review-loop-rules.toml)
    /// instead of yours.
    #[arg(long)]
    pub(crate) repo: bool,
}

impl Target {
    fn scope(&self) -> Scope {
        if self.repo {
            Scope::Repository
        } else {
            Scope::User
        }
    }
}

/// Runs `command` and prints the rules it is about.
pub fn execute(
    command: &RuleCommand,
    config: &Config,
    store: &Store,
    json: bool,
    out: &mut dyn Write,
) -> Result<()> {
    for rule in apply(command, config, store)? {
        print(&rule, json, out)?;
    }
    Ok(())
}

/// Runs `command` and returns the rules it is about: every rule for `List`,
/// else the one it added or removed.
pub(crate) fn apply(command: &RuleCommand, config: &Config, store: &Store) -> Result<Vec<Scoped>> {
    let files = &config.rule_files;
    let (scope, rule) = match command {
        RuleCommand::List => return Ok(config.rules.clone()),
        RuleCommand::Rm { id, to } => (to.scope(), files.remove(to.scope(), id)?),
        RuleCommand::Add {
            id,
            description,
            reply,
            example,
            only,
            to,
        } => {
            let rule = Rule {
                id: id.clone(),
                description: description.clone(),
                reply: reply.clone(),
                bot: only.bot.clone(),
                path: only.path.clone(),
                example: example.clone(),
            };
            files.add(to.scope(), rule.clone())?;
            (to.scope(), rule)
        }
        RuleCommand::Promote(args) => {
            let rule = promoted(store, args)?;
            files.add(args.to.scope(), rule.clone())?;
            (args.to.scope(), rule)
        }
    };
    Ok(vec![Scoped { scope, rule }])
}

/// The rule made from a rejected finding.
fn promoted(store: &Store, args: &PromoteArgs) -> Result<Rule> {
    let PromoteArgs {
        pr,
        finding,
        id,
        description,
        reply,
        any_bot,
        only,
        ..
    } = args;
    let entries = store.load(pr)?;
    let Some(entry) = store::find(&entries, &finding.to_string()) else {
        bail!("finding {finding} of {pr} is not recorded");
    };
    if entry.kind != Kind::Rejected || entry.rule.is_some() {
        bail!("finding {finding} is not a rejected finding of its own");
    }
    let Some(root) = store::root(&entries, entry) else {
        bail!("can't find the finding that {finding} repeats");
    };
    let reason = root.reason.clone().unwrap_or_default();
    let bot = if *any_bot || only.bot.is_some() {
        None
    } else if root.bot.is_none() {
        bail!("finding {finding} is not of a known bot: name one with --bot, or use --any-bot");
    } else {
        root.bot.clone()
    };
    Ok(Rule {
        id: id.to_owned(),
        description: description.clone().unwrap_or_else(|| reason.clone()),
        reply: reply.clone().unwrap_or(reason),
        bot: only.bot.clone().or(bot),
        path: only.path.clone(),
        example: Some(root.finding.clone()),
    })
}

fn print(scoped: &Scoped, json: bool, out: &mut dyn Write) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(scoped)?)?;
        return Ok(());
    }
    let rule = &scoped.rule;
    let text = format!(
        "RULE {} {} {} {}: {}",
        rule.id,
        scoped.scope.as_str(),
        rule.bot.as_deref().unwrap_or("-"),
        rule.path.as_deref().unwrap_or("-"),
        rule.description
    );
    writeln!(out, "{}", one_line(&text))?;
    Ok(())
}
