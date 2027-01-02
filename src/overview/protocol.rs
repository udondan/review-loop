//! What the host and the overview tell each other.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::details::{Bots, Details, Tab, Tabs};
use super::state::{Card, Totals};
use super::window::Session;

/// What the host tells.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Message {
    /// - `window`: what the window is: `folders`, `keep_merged`, `version`
    ///   and `pid`. It comes first, and again when one of them changes.
    /// - `look`: whether the user has the page in sight, in `looking`. Only
    ///   then GitHub is asked for what is new.
    /// - `hello`: a page was opened: answers with the state.
    /// - `refresh`: reads all from GitHub.
    /// - `sample`: shows the sample data, or the real pull requests again.
    /// - `find`: looks for the pull request `pr`; `show` shows it.
    /// - What the buttons of the page send: `select`, `tab`, `switch`,
    ///   `reset`, `remove`, and to open something, `pr`, `check`, `finding`,
    ///   `page`, `session` and `tree`. The page names a pull request and an
    ///   index, never a path or a link.
    #[serde(rename = "do")]
    pub what: String,
    pub pr: Option<String>,
    pub i: usize,
    pub tab: Option<Tab>,
    pub bot: String,
    pub looking: bool,
    #[serde(flatten)]
    pub window: Window,
}

/// A window, as its host tells.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Window {
    pub folders: Vec<PathBuf>,
    /// How many minutes merged and closed pull requests stay; anything but a
    /// number is until they are removed.
    pub keep_merged: String,
    /// The version of the extension that shows the page, if one does.
    pub version: Option<String>,
    /// The process that starts the chats of the window.
    pub pid: Option<u32>,
}

/// What the host has to open.
#[derive(Debug, Serialize)]
#[serde(tag = "what", rename_all = "lowercase")]
pub(super) enum Open {
    /// A web page.
    Page { url: String },
    /// A file, at a line.
    File { path: PathBuf, line: u64 },
    /// A worktree.
    Tree { path: PathBuf },
    /// An agent session, with where it runs, as the card says it, and the
    /// processes above its own, the nearest first.
    Session {
        #[serde(flatten)]
        session: Session,
        place: Option<String>,
        pids: Vec<u32>,
    },
    /// Nothing: this is sample data.
    Sample,
}

/// What the page shows.
#[derive(Debug, Serialize)]
pub(super) struct Page<'a> {
    pub cards: &'a [Card],
    /// The pull request whose details show. One always does, so the page
    /// keeps its shape: the one chosen, or the first.
    pub selected: Option<&'a String>,
    pub details: Option<&'a Details>,
    pub tabs: Option<Tabs>,
    pub tab: Option<Tab>,
    /// The bot a press switches right now, and why the last switch failed.
    pub busy: Option<&'a Busy>,
    pub failed: Option<&'a String>,
    /// The bots of the checkout, while there is no pull request.
    pub plain: Option<Bots>,
    pub versions: Versions,
    pub sample: bool,
    pub totals: Totals,
    /// Whether the pull requests were looked for.
    pub found: bool,
    pub paused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Busy {
    pub pr: Option<String>,
    pub bot: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct Versions {
    pub text: String,
    /// Whether the extension is of another version than rlp.
    pub differ: bool,
}

pub(super) fn versions(extension: Option<&str>, rlp: &str) -> Versions {
    let core = |version: &str| version.split(['-', '+']).next().map(str::to_owned);
    Versions {
        text: extension.map_or_else(
            || format!("rlp {rlp}"),
            |own| format!("extension {own} · rlp {rlp}"),
        ),
        differ: extension.is_some_and(|own| core(own) != core(rlp)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_differ_only_by_what_counts() {
        let text = |extension, rlp| {
            let got = versions(extension, rlp);
            (got.text, got.differ)
        };
        let same = "extension 1.2.3 · rlp 1.2.3-dev".to_owned();
        assert_eq!(text(Some("1.2.3"), "1.2.3-dev"), (same, false));
        assert!(text(Some("1.2.3"), "1.2.4").1);
        assert_eq!(text(None, "1.2.3"), ("rlp 1.2.3".to_owned(), false));
    }
}
