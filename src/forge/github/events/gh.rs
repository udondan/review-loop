//! The events of a pull request through a command, such as
//! `gh event listen`, for accounts GitHub enables its event subscriptions
//! for in gh only.

use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Notify;

use super::EVENT_TYPES;

/// How gh starts the line it prints each time the stream is attached.
const ATTACHED: &str = "Listening for events";

/// Runs `command` for the events of the pull request at `resource`, as
/// `token`, and wakes `wake` up at each event and each attach; why it
/// ended. The command reconnects and subscribes again by itself.
pub(super) async fn follow(
    command: &[String],
    resource: &str,
    token: &str,
    wake: &Notify,
) -> String {
    let Some((program, args)) = command.split_first() else {
        return "no command to listen with".to_owned();
    };
    let spawned = Command::new(program)
        .args(args)
        .args([
            "--resource",
            resource,
            "--event",
            &EVENT_TYPES.join(","),
            "--follow",
        ])
        .env("GH_TOKEN", token)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(err) => return format!("can't run {program}: {err}"),
    };
    let mut events = BufReader::new(child.stdout.take().expect("stdout is piped")).lines();
    let mut notes = BufReader::new(child.stderr.take().expect("stderr is piped")).lines();
    let (mut more_events, mut more_notes) = (true, true);
    let mut last = String::new();
    while more_events || more_notes {
        tokio::select! {
            line = events.next_line(), if more_events => match line {
                Ok(Some(_)) => wake.notify_one(),
                _ => more_events = false,
            },
            line = notes.next_line(), if more_notes => match line {
                Ok(Some(line)) if line.starts_with(ATTACHED) => wake.notify_one(),
                Ok(Some(line)) if !line.trim().is_empty() => last = line,
                Ok(Some(_)) => {}
                _ => more_notes = false,
            },
        }
    }
    if last.is_empty() {
        let status = child.wait().await;
        last = status.map_or_else(|err| err.to_string(), |status| status.to_string());
    }
    format!("{program} ended: {last}")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn sh(script: &str) -> Vec<String> {
        vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()]
    }

    #[tokio::test]
    async fn wakes_at_each_event_and_attach() {
        let wake = Notify::new();
        let script = r#"echo "Listening for events." >&2; echo '{"type":"x"}'; echo >&2; echo "stream broke" >&2"#;
        let why = follow(&sh(script), "r", "t", &wake).await;
        assert_eq!(why, "sh ended: stream broke");
        let woken = tokio::time::timeout(Duration::from_secs(1), wake.notified()).await;
        assert!(woken.is_ok());
    }

    #[tokio::test]
    async fn passes_the_pull_request_and_the_token() {
        let wake = Notify::new();
        let script = r#"echo "$GH_TOKEN $0 $1 $4" >&2"#;
        let why = follow(&sh(script), "https://github.com/o/r/pull/1", "t", &wake).await;
        assert_eq!(
            why,
            "sh ended: t --resource https://github.com/o/r/pull/1 --follow"
        );
    }

    #[tokio::test]
    async fn tells_how_the_command_ended() {
        let wake = Notify::new();
        assert_eq!(
            follow(&sh("exit 3"), "r", "t", &wake).await,
            "sh ended: exit status: 3"
        );
        assert!(
            follow(&["no-such-program-rlp".to_owned()], "r", "t", &wake)
                .await
                .starts_with("can't run no-such-program-rlp: ")
        );
        assert_eq!(
            follow(&[], "r", "t", &wake).await,
            "no command to listen with"
        );
    }
}
