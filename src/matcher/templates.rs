//! The language models `rlp` knows how to call, from `[llm]`.

use std::time::Duration;

use anyhow::{Result, bail};

use super::CommandBackend;
use crate::config::{LlmConfig, LlmTemplate};

/// The backend `config` describes; `None` when no model is configured.
pub fn backend(config: &LlmConfig) -> Result<Option<CommandBackend>> {
    let timeout = Duration::from_secs(config.timeout_secs);
    let owned = |list: &[&str]| list.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
    match config.template {
        LlmTemplate::None => Ok(None),
        LlmTemplate::ClaudeCli => {
            // One answer, without tools, MCP servers, commands or a saved
            // session.
            let mut argv = owned(&[
                "claude",
                "-p",
                "--output-format",
                "json",
                "--json-schema",
                "{schema}",
                "--tools",
                "",
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--no-session-persistence",
            ]);
            if let Some(model) = &config.model {
                argv.extend(["--model".to_owned(), model.clone()]);
            }
            if let Some(budget) = config.max_budget_usd {
                argv.extend(["--max-budget-usd".to_owned(), budget.to_string()]);
            }
            let pointers = owned(&["/structured_output", "/result"]);
            Ok(Some(CommandBackend::new(argv, pointers, timeout)))
        }
        LlmTemplate::Command => {
            if config.command.is_empty() {
                bail!("llm.template is \"command\", but llm.command is empty");
            }
            Ok(Some(CommandBackend::new(
                config.command.clone(),
                vec![config.output_pointer.clone()],
                timeout,
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(template: LlmTemplate) -> LlmConfig {
        LlmConfig {
            template,
            model: None,
            max_budget_usd: None,
            timeout_secs: 5,
            command: Vec::new(),
            output_pointer: String::new(),
        }
    }

    #[test]
    fn builds_the_templates() {
        assert!(backend(&config(LlmTemplate::None)).unwrap().is_none());

        let claude = backend(&config(LlmTemplate::ClaudeCli)).unwrap().unwrap();
        assert_eq!(claude.argv()[..2], ["claude", "-p"]);
        assert!(!claude.argv().contains(&"--model".to_owned()));
        assert_eq!(claude.pointers(), ["/structured_output", "/result"]);
        let claude = backend(&LlmConfig {
            model: Some("m".into()),
            max_budget_usd: Some(0.25),
            ..config(LlmTemplate::ClaudeCli)
        })
        .unwrap()
        .unwrap();
        assert_eq!(
            claude.argv()[claude.argv().len() - 4..],
            ["--model", "m", "--max-budget-usd", "0.25"]
        );

        let err = backend(&config(LlmTemplate::Command)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "llm.template is \"command\", but llm.command is empty"
        );
        let command = backend(&LlmConfig {
            command: vec!["m".into(), "{schema}".into()],
            output_pointer: "/out".into(),
            ..config(LlmTemplate::Command)
        })
        .unwrap()
        .unwrap();
        assert_eq!(command.argv(), ["m", "{schema}"]);
        assert_eq!(command.pointers(), ["/out"]);
    }
}
