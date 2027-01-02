//! The overview in cmux: a server on this machine shows the page of the
//! extension for VS Code to a browser in the Dock of a window of cmux. One
//! server runs for each window, as long as the window has the page open.

mod act;
mod client;
mod http;
pub mod open;
pub mod serve;

use std::fs::{self, OpenOptions};
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::store::{Store, replace};

/// The server of a window, as it notes itself for `rlp open`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    port: u16,
    version: String,
}

/// The files of the overview in cmux.
#[derive(Debug, Clone)]
struct Files {
    dir: PathBuf,
}

impl Files {
    fn new(store: &Store) -> Self {
        Self { dir: store.cmux() }
    }

    fn of(&self, window: &str, ending: &str) -> PathBuf {
        // An ID of cmux; whatever else it may be stays in the folder.
        let name: String = window
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        self.dir.join(format!("{name}.{ending}"))
    }

    fn note(&self, window: &str) -> Option<Note> {
        serde_json::from_slice(&fs::read(self.of(window, "server")).ok()?).ok()
    }

    /// Holds the lock of a window while its server runs; None if another
    /// server has it.
    fn lock(&self, window: &str) -> Result<Option<fs::File>> {
        fs::create_dir_all(&self.dir)?;
        let mut options = OpenOptions::new();
        let file = options
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.of(window, "lock"))?;
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            locked => Ok(locked.map(|()| Some(file))?),
        }
    }

    /// The secret part of the address of every page. Only the user can read
    /// it, and nobody without it gets an answer.
    fn key(&self) -> Result<String> {
        let path = self.dir.join("key");
        let read = || -> Option<String> { serde_json::from_slice(&fs::read(&path).ok()?).ok() };
        if let Some(key) = read() {
            return Ok(key);
        }
        let mut bytes = [0; 24];
        getrandom::fill(&mut bytes).context("no random numbers for a key")?;
        let key = bytes.map(|b| format!("{b:02x}")).concat();
        replace(&path, &key).with_context(|| format!("can't write {}", path.display()))?;
        // Of two that start at once, the last one written counts for both.
        Ok(read().unwrap_or(key))
    }
}
