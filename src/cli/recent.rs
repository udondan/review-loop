//! Which pull requests `rlp` worked on, where and for whom, so an overview
//! of several checkouts and agent sessions can tell.

use std::io::Write;

use anyhow::Result;

use super::{Command, Env, RuleCommand};
use crate::pr_ref::PrRef;
use crate::store::{Session, Store};
use crate::text::one_line;

/// The variables that agents set for the commands of a session to its ID. An
/// agent that another one started comes first: it runs the command.
const SESSIONS: [(&str, &str); 2] = [
    ("codex", "CODEX_THREAD_ID"),
    ("claude", "CLAUDE_CODE_SESSION_ID"),
];

/// The agent session that runs `rlp`, if `variable` tells of one.
pub(super) fn session(variable: impl Fn(&str) -> Option<String>) -> Option<Session> {
    SESSIONS.iter().find_map(|(agent, name)| {
        variable(name).map(|id| Session {
            agent: (*agent).to_owned(),
            id,
        })
    })
}

/// The pull request `command` works on. Not one that is only shown: with a
/// maximum age, as an editor or a status line asks; nor the one of the gate,
/// which runs in CI.
fn worked_on(command: &Command) -> Option<&PrRef> {
    match command {
        Command::Reject { pr, .. }
        | Command::Fixed { pr, .. }
        | Command::Record { pr, .. }
        | Command::Check { pr, .. }
        | Command::Request { pr, .. }
        | Command::Waive { pr, .. }
        | Command::Status { pr, max_age: None }
        | Command::Report { pr, max_age: None } => Some(pr),
        Command::Ready(args) if args.max_age.is_none() => Some(&args.ready.pr),
        Command::Merge(args) => Some(&args.ready.pr),
        Command::Watch(args) => Some(&args.pr),
        Command::Rule(RuleCommand::Promote(args)) => Some(&args.pr),
        _ => None,
    }
}

/// Notes the pull request `command` works on, before it runs, as a watch may
/// take hours.
pub(super) fn note_command(command: &Command, env: &Env, store: &Store) {
    if let Some(pr) = worked_on(command) {
        note(pr, env, store);
    }
}

/// Notes that `rlp` works on `pr` in the directory and session of `env`.
/// Where that can't be written, the command goes on without it.
pub(crate) fn note(pr: &PrRef, env: &Env, store: &Store) {
    let _ = store.note_use(pr, &env.cwd, env.session.as_ref());
}

/// Runs `rlp recent`.
pub(super) fn recent(store: &Store, json: bool, out: &mut dyn Write) -> Result<()> {
    for used in store.uses() {
        if json {
            writeln!(out, "{}", serde_json::to_string(&used)?)?;
            continue;
        }
        let session = used.session.map_or_else(
            || "-".to_owned(),
            |session| format!("{} {}", session.agent, one_line(&session.id)),
        );
        let at = used.at.strftime("%Y-%m-%dT%H:%M:%SZ");
        let directory = used.directory.display().to_string();
        writeln!(out, "{at} {} {session} {}", used.pr, one_line(&directory))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_session_of_the_agent_that_runs_it() {
        let claude = |name: &str| (name == "CLAUDE_CODE_SESSION_ID").then(|| "a".to_owned());
        let found = session(claude).unwrap();
        assert_eq!((found.agent.as_str(), found.id.as_str()), ("claude", "a"));
        // Codex, started by Claude Code.
        assert_eq!(session(|_| Some("b".to_owned())).unwrap().agent, "codex");
        assert_eq!(session(|_| None), None);
    }
}
