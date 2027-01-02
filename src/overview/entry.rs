//! What is known of a pull request: the JSON that `rlp` printed of it, as far
//! as the overview shows it. The cache keeps it in the same form.

// The fields have the names of the JSON.
#![allow(clippy::struct_excessive_bools, clippy::struct_field_names)]

use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};

/// A pull request as it was read last.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub ready: Option<Ready>,
    pub report: Option<Report>,
    pub list: Option<List>,
    /// Why a part could not be read.
    pub error: Option<String>,
    pub report_error: Option<String>,
    pub list_error: Option<String>,
    /// From before this start, and maybe changed since.
    pub old: bool,
    /// When the readiness was read, and when it was read from GitHub, in ms.
    #[serde(skip)]
    pub checked: i64,
    #[serde(skip)]
    pub fresh: i64,
}

impl Entry {
    /// Whether nothing of it has to be read any more: it was merged, all of
    /// it was read, and no check runs.
    pub fn is_final(&self) -> bool {
        self.report.is_some()
            && self.list.is_some()
            && self.ready.as_ref().is_some_and(|ready| {
                ready.closed && ready.merged && ready.checks.iter().all(|c| c.state != "pending")
            })
    }

    pub fn is_merged(&self) -> bool {
        self.ready.as_ref().is_some_and(|ready| ready.merged)
    }

    pub fn is_closed(&self) -> bool {
        self.ready.as_ref().is_some_and(|ready| ready.closed)
    }
}

/// The JSON of `rlp ready`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ready {
    pub title: Option<String>,
    pub ready: bool,
    pub closed: bool,
    pub merged: bool,
    pub conflict: bool,
    pub behind: bool,
    /// The checks that did not pass, then those that did.
    pub checks: Vec<Check>,
    pub passed: Vec<Check>,
    pub bots: Vec<Bot>,
    pub open_threads: Vec<Finding>,
    pub stamp: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub state: String,
    pub url: Option<String>,
    pub skipped: bool,
}

/// A bot the pull request waits for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bot {
    pub bot: String,
    pub state: String,
    pub ready: bool,
    pub waived: bool,
    pub passes: u32,
    pub needed: u32,
}

/// An open review thread, an open finding or a recorded one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Finding {
    #[serde(deserialize_with = "id")]
    pub id: String,
    pub bot: Option<String>,
    pub author: Option<String>,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub url: Option<String>,
    pub finding: Option<String>,
    /// Of a recorded one: `fixed` or `rejected`, and why.
    pub kind: String,
    pub reason: Option<String>,
    pub fixed_sha: Option<String>,
    pub same_as: Option<String>,
    pub rule: Option<String>,
}

/// An ID, which is a number in the JSON of a thread and a text in that of a
/// finding.
fn id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Number(u64),
        Text(String),
    }
    Ok(match Id::deserialize(deserializer)? {
        Id::Number(number) => number.to_string(),
        Id::Text(text) => text,
    })
}

/// The JSON of `rlp report`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub open: Vec<Finding>,
    pub entries: Vec<Finding>,
}

/// The JSON of `rlp bots`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub source: String,
    pub bots: Vec<Listed>,
    pub warning: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listed {
    pub bot: String,
    /// `on`, `off`, or `auto` while no list chooses the bots.
    pub active: String,
    /// Whether a label of the pull request switches it.
    pub label: bool,
    pub review: Option<Review>,
}

impl Listed {
    pub fn is_on(&self) -> bool {
        self.active != "off"
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    pub state: String,
    pub rounds: Rounds,
    pub findings: Findings,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rounds {
    pub clean: u32,
    pub findings: u32,
    pub quota: u32,
    pub error: u32,
    pub declined: u32,
    pub pending: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Findings {
    pub total: usize,
    pub open: usize,
}
