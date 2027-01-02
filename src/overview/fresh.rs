//! Which pull requests to read when, so what shows is fresh and GitHub is
//! asked as little as possible.

use super::entry::Entry;
use super::read::{ANY_S, Depth, FRESH_S, Reader};
use super::window::Row;

/// When to read from GitHub again: a little later, so what was read last is
/// old enough to be read anew.
const STALE_MS: i64 = 130_000;

impl Reader {
    /// Whether nothing of a pull request has to be read any more.
    fn is_final(&self, pr: &str) -> bool {
        self.entries.get(pr).is_some_and(Entry::is_final)
    }

    /// Takes the pull requests of the window: forgets the others, recalls
    /// what was known of each before, and reads those not read yet.
    pub fn take(&mut self, rows: &[Row]) {
        self.entries
            .retain(|pr, _| rows.iter().any(|r| r.pr == *pr));
        for row in rows {
            if self.entries.contains_key(&row.pr) || self.is_busy(&row.pr) {
                continue;
            }
            self.recall(&row.pr);
            if !self.is_final(&row.pr) {
                self.want(row, Depth::Card, ANY_S);
            }
        }
    }

    /// Reads the details of all, once every card has its state, so a click
    /// shows them at once.
    pub fn read_details(&mut self, rows: &[Row]) {
        for row in rows {
            let is_missing = self.entries.get(&row.pr).is_some_and(|e| {
                let report = e.report.is_none() && e.report_error.is_none();
                let list = e.list.is_none() && e.list_error.is_none();
                e.ready.is_some() && (report || list)
            });
            if is_missing {
                self.want(row, Depth::Details, ANY_S);
            }
        }
    }

    /// Reads pull requests from what rlp keeps, after a part of them changed.
    pub fn read_again<'a>(&mut self, rows: impl IntoIterator<Item = &'a Row>) {
        for row in rows {
            if !self.is_final(&row.pr) {
                self.want(row, Depth::All, ANY_S);
            }
        }
    }

    /// Reads those again whose stamp file changed since the last look.
    pub fn read_changed(&mut self, rows: &[Row]) {
        let mut changed = Vec::new();
        for row in rows {
            let ready = self.entries.get(&row.pr).and_then(|e| e.ready.as_ref());
            let Some(file) = ready.and_then(|r| r.stamp.clone()) else {
                continue;
            };
            // A read of this window moves the stamp too, and looks at it at the end.
            if self.is_running(&row.pr) {
                continue;
            }
            if self.is_changed(file) {
                changed.push(row);
            }
        }
        self.read_again(changed);
    }

    /// Reads what is old from GitHub: all pull requests are in sight at once.
    /// Also closed ones, which may be open again, and merged ones with a
    /// running check.
    pub fn read_old(&mut self, rows: &[Row], now: i64) {
        for row in rows {
            let Some(entry) = self.entries.get_mut(&row.pr) else {
                continue;
            };
            if entry.is_final() || now - entry.fresh < STALE_MS {
                continue;
            }
            // Also when the read fails, the next one waits its time.
            entry.fresh = now;
            self.want(row, Depth::All, FRESH_S);
        }
    }

    /// Reads all from GitHub now.
    pub fn read_all(&mut self, rows: &[Row]) {
        for row in rows {
            self.want(row, Depth::All, 0);
        }
    }
}
