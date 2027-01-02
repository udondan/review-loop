//! Invented pull requests in the JSON format of rlp, one for every look.

use std::collections::HashSet;

use serde::Deserialize;

use super::state::Entries;
use super::window::Row;

/// The repository of most of them, whose name the cards leave out.
pub const REPO: &str = "example/app#";

#[derive(Debug, Deserialize)]
pub struct Sample {
    pub rows: Vec<Row>,
    pub entries: Entries,
    /// Those the user removed.
    #[serde(skip)]
    pub removed: HashSet<String>,
}

impl Sample {
    pub fn new() -> Self {
        serde_json::from_str(include_str!("sample.json")).expect("valid sample data")
    }
}
