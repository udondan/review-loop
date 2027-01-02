//! The commands of rlp that read a pull request, and what they came to.

use std::path::PathBuf;
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;

/// What a program came to.
#[derive(Debug, Clone, Default)]
pub struct Output {
    /// None if it did not start or was stopped.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    /// Why it failed, in one line.
    pub fn error(&self) -> String {
        let lines = || self.stderr.lines().map(str::trim).filter(|l| !l.is_empty());
        let is_error = |l: &&str| ["rlp:", "error:"].iter().any(|p| l.starts_with(p));
        let is_warning = |l: &&str| l.starts_with("rlp: warning:");
        let found = lines().find(|l| is_error(l) && !is_warning(l));
        let found = found.or_else(|| lines().next_back());
        found.unwrap_or("rlp did not run").to_owned()
    }
}

/// When GitHub answers again, in ms, if an error tells of a rate limit.
pub(super) fn limit_of(error: &str) -> Option<i64> {
    static RESET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"the limit resets at (\S+)").expect("a valid pattern"));
    let at = RESET.captures(error)?[1].parse::<Timestamp>().ok()?;
    Some(at.as_millisecond())
}

/// A part of a pull request, which a command of rlp tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Ready,
    Report,
    Bots,
}

/// A command to run.
#[derive(Debug, Clone)]
pub struct Ask {
    pub pr: String,
    pub part: Part,
    pub max_age: u64,
    /// Where: in the first of these directories that exists.
    pub cwd: Vec<PathBuf>,
}

impl Ask {
    pub fn args(&self) -> Vec<String> {
        let command = match self.part {
            Part::Ready => "ready",
            Part::Report => "report",
            Part::Bots => "bots",
        };
        let age = self.max_age.to_string();
        ["--json", command, &self.pr, "--max-age", &age]
            .map(str::to_owned)
            .into()
    }
}
