//! A language model behind any command: it reads the prompt on standard
//! input and prints its answer as JSON.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use super::{LlmBackend, MatchRequest, MatchResponse, SCHEMA, prompt};

/// Runs a command for every comparison.
#[derive(Debug, Clone)]
pub struct CommandBackend {
    /// The program and its arguments; `{schema}` in an argument becomes the
    /// JSON schema of the answer.
    argv: Vec<String>,
    /// Where the answer is in the printed JSON, tried in order. A string
    /// there is parsed as JSON again.
    pointers: Vec<String>,
    timeout: Duration,
}

impl CommandBackend {
    pub fn new(argv: Vec<String>, pointers: Vec<String>, timeout: Duration) -> Self {
        Self {
            argv,
            pointers,
            timeout,
        }
    }

    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    pub fn pointers(&self) -> &[String] {
        &self.pointers
    }
}

impl LlmBackend for CommandBackend {
    async fn match_findings(&self, request: &MatchRequest) -> Result<MatchResponse> {
        let (program, args) = self
            .argv
            .split_first()
            .context("the language model command is empty")?;
        let prompt = prompt(request)?;
        // An empty directory: the model has no reason to look at files.
        let dir = tempfile::TempDir::new().context("can't create a directory for the model")?;
        // The command runs in another directory, so a relative path to it
        // is resolved here first.
        let path = Path::new(program);
        let program_path = if path.is_relative() && path.components().count() > 1 {
            std::env::current_dir()
                .context("can't read the current directory")?
                .join(path)
        } else {
            path.to_path_buf()
        };
        let mut child = Command::new(program_path)
            .args(args.iter().map(|a| a.replace("{schema}", SCHEMA)))
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("can't run {program}"))?;
        let mut stdin = child.stdin.take().context("no input to the model")?;
        let write = async move {
            // A command that does not read its input is fine.
            let _ = stdin.write_all(prompt.as_bytes()).await;
        };
        let (output, ()) = tokio::time::timeout(self.timeout, async {
            tokio::join!(child.wait_with_output(), write)
        })
        .await
        .map_err(|_| anyhow!("{program} took longer than {}s", self.timeout.as_secs()))?;
        let output = output.with_context(|| format!("can't run {program}"))?;
        if !output.status.success() {
            bail!(
                "{program} failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        parse(&String::from_utf8_lossy(&output.stdout), &self.pointers)
            .with_context(|| format!("can't read the answer of {program}"))
    }
}

/// The answer in `stdout`, at the first of `pointers` that holds one.
fn parse(stdout: &str, pointers: &[String]) -> Result<MatchResponse> {
    let value: Value = serde_json::from_str(stdout.trim()).context("it is not JSON")?;
    pointers
        .iter()
        .filter_map(|pointer| value.pointer(pointer))
        .find_map(|found| {
            let found = match found {
                Value::String(text) => serde_json::from_str(strip_fence(text)).ok()?,
                other => other.clone(),
            };
            serde_json::from_value(found).ok()
        })
        .ok_or_else(|| anyhow!("it has no results at {}", pointers.join(" or ")))
}

/// `text` without a Markdown code fence around it.
fn strip_fence(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
        .map_or(text, |inner| inner.trim_start_matches("json").trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointers(list: &[&str]) -> Vec<String> {
        list.iter().map(|&p| p.to_owned()).collect()
    }

    #[test]
    fn reads_the_answer_where_it_is() {
        let answer = r#"{"results":[{"finding":"2","candidate":"1","certain":true,"why":"w"}]}"#;
        let expected: MatchResponse = serde_json::from_str(answer).unwrap();
        assert_eq!(parse(answer, &pointers(&[""])).unwrap(), expected);
        let envelope = serde_json::json!({ "structured_output": null, "result": format!("```json\n{answer}\n```") });
        assert_eq!(
            parse(
                &envelope.to_string(),
                &pointers(&["/structured_output", "/result"])
            )
            .unwrap(),
            expected
        );
        let err =
            |stdout: &str| format!("{:#}", parse(stdout, &pointers(&["/a", "/b"])).unwrap_err());
        assert_eq!(
            err("nope"),
            "it is not JSON: expected ident at line 1 column 2"
        );
        assert_eq!(
            err(r#"{"a":"text","b":{}}"#),
            "it has no results at /a or /b"
        );
    }

    #[test]
    fn strips_code_fences() {
        assert_eq!(strip_fence(" ```json\n{}\n``` "), "{}");
        assert_eq!(strip_fence("```\n{}```"), "{}");
        assert_eq!(strip_fence("{}"), "{}");
        assert_eq!(strip_fence("```{}"), "```{}");
    }
}
