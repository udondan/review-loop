//! References to pull requests, as given on the command line.

use std::fmt;
use std::str::FromStr;

use anyhow::{Context, Result, bail};

/// A pull request on GitHub. Only parsing builds one, so its parts are
/// always valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrRef {
    owner: String,
    repo: String,
    number: u64,
}

impl PrRef {
    fn new(owner: &str, repo: &str, number: &str) -> Result<Self> {
        let valid = |part: &str| {
            !matches!(part, "" | "." | "..")
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        };
        if !valid(owner) || !valid(repo) {
            bail!("invalid repository {owner}/{repo}");
        }
        let number: u64 = number
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .with_context(|| format!("invalid pull request number {number:?}"))?;
        Ok(Self {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            number,
        })
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    pub fn number(&self) -> u64 {
        self.number
    }

    /// The file name stem under which the store keeps this pull request.
    /// GitHub names ignore case, so the key is in lower case.
    pub fn store_key(&self) -> String {
        format!("{}__{}__{}", self.owner, self.repo, self.number).to_lowercase()
    }
}

impl FromStr for PrRef {
    type Err = anyhow::Error;

    /// Parses `owner/repo#123`, `github:owner/repo#123` or a pull request URL
    /// like `https://github.com/owner/repo/pull/123`.
    fn from_str(input: &str) -> Result<Self> {
        let usage = || {
            format!(
                "invalid pull request {input:?}: expected owner/repo#123, \
                 github:owner/repo#123 or a pull request URL"
            )
        };
        let text = input.trim();
        let text = text.strip_prefix("github:").unwrap_or(text);
        if let Some(path) = text.strip_prefix("https://github.com/") {
            let path = path.split(['?', '#']).next().unwrap_or_default();
            return match path.split('/').collect::<Vec<_>>()[..] {
                [owner, repo, "pull", number, ..] => Self::new(owner, repo, number),
                _ => bail!(usage()),
            };
        }
        let (repo, number) = text.split_once('#').with_context(usage)?;
        let (owner, repo) = repo.split_once('/').with_context(usage)?;
        Self::new(owner, repo, number).with_context(usage)
    }
}

impl fmt::Display for PrRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}#{}", self.owner, self.repo, self.number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(input: &str) -> Result<PrRef> {
        input.parse()
    }

    #[test]
    fn parses_all_forms() {
        let expected = PrRef {
            owner: "octo".into(),
            repo: "hello.rs".into(),
            number: 42,
        };
        for input in [
            "octo/hello.rs#42",
            " github:octo/hello.rs#42 ",
            "https://github.com/octo/hello.rs/pull/42",
            "https://github.com/octo/hello.rs/pull/42/files?w=1",
            "https://github.com/octo/hello.rs/pull/42#discussion_r1",
        ] {
            assert_eq!(pr(input).unwrap(), expected, "{input}");
        }
        assert_eq!(expected.to_string(), "octo/hello.rs#42");
        assert_eq!(expected.store_key(), "octo__hello.rs__42");
        assert_eq!(
            pr("Octo/Hello.rs#42").unwrap().store_key(),
            "octo__hello.rs__42"
        );
    }

    #[test]
    fn rejects_invalid_input() {
        for input in [
            "octo/hello",
            "octo#1",
            "/repo#1",
            "octo/#1",
            "octo/a/b#1",
            "octo/repo#0",
            "octo/repo#x",
            "octo/..#1",
            "octo/.#1",
            "octo/a\\b#1",
            "octo/a b#1",
            "https://github.com/octo/repo/issues/1",
            "https://github.com/octo",
        ] {
            let err = pr(input).unwrap_err();
            assert!(
                format!("{err:#}").contains("expected owner/repo#123"),
                "{input}: {err:#}"
            );
        }
    }
}
