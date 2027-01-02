//! When to look for worktrees, sessions and pull requests, and what follows.

use std::collections::BTreeSet;

use super::discover::Found;
use super::read::now_ms;
use super::window::{OpenPull, joined};
use super::{Done, Overview};

/// Worktrees and sessions are local files; the list of open pull requests is
/// not.
const LOCAL_MS: i64 = 15_000;
const OPEN_MS: i64 = 60_000;

/// A search for pull requests: whether to ask GitHub for the open ones also
/// where no worktree changed, and what to do once it is done.
#[derive(Debug, Default)]
pub(super) struct Search {
    pub ask: bool,
    pub refresh: bool,
    pub finds: Vec<String>,
}

impl Overview {
    /// Looks for worktrees, sessions and pull requests; one search at a time.
    pub(super) fn search(&mut self, search: Search) {
        if self.search.is_some() {
            let next = self.next.get_or_insert_default();
            next.ask |= search.ask;
            next.refresh |= search.refresh;
            next.finds.extend(search.finds);
            return;
        }
        self.search = Some(search);
        self.local_at = now_ms();
        let job = self.tools.clone().discover(self.window.folders.clone());
        self.jobs.push(Box::pin(async { Done::Found(job.await) }));
    }

    pub(super) fn discovered(&mut self, found: Found) {
        let is_same = self.open_at > 0 && found.repos == self.listed;
        self.repos.clone_from(&found.repos);
        self.work = found.work;
        self.parents = found.parents;
        // What is known already shows before GitHub answers.
        self.settle();
        if self.rows_shown().is_empty() {
            self.read_plain();
        }
        if is_same && !self.search.as_ref().is_some_and(|s| s.ask) {
            return self.searched();
        }
        self.listed = found.repos;
        let repos = self.repos.iter().flat_map(|r| r.remotes.values().cloned());
        let repos: BTreeSet<_> = repos.collect();
        let cwd = self.repos.first().map(|r| r.root.clone());
        let job = self.tools.clone().open(repos.into_iter().collect(), cwd);
        self.jobs.push(Box::pin(async { Done::Listed(job.await) }));
    }

    pub(super) fn listed(&mut self, lists: Vec<(String, Option<Vec<OpenPull>>)>) {
        for (repo, open) in &lists {
            let count = open
                .as_ref()
                .map_or("failed".to_owned(), |o| o.len().to_string());
            self.tell("log", format!("gh pr list {repo}: {count}"));
        }
        self.memory.list(lists);
        self.open_at = now_ms();
        self.settle();
        self.searched();
    }

    /// Ends a search and starts the next.
    pub(super) fn searched(&mut self) {
        let search = self.search.take().unwrap_or_default();
        if search.refresh {
            self.reader.read_all(&self.rows);
        }
        for pr in search.finds {
            self.found(&pr);
        }
        if let Some(next) = self.next.take() {
            self.search(next);
        }
    }

    /// Takes the pull requests of the worktrees and sessions, and reads those
    /// not read yet.
    pub(super) fn settle(&mut self) {
        for repo in &mut self.repos {
            let names: BTreeSet<_> = repo.remotes.values().collect();
            repo.prs = self.memory.open(names);
        }
        self.rows = joined(&self.repos, &self.work);
        // Of those nobody works on any more, only the open ones are read.
        self.rows.retain(|row| row.open || row.live);
        self.reader.take(&self.rows);
        self.draw_soon();
    }

    pub(super) fn tick(&mut self) {
        // Nothing is read while the sample data shows, or before the host
        // told what the window is.
        if self.sample.is_some() || self.local_at == 0 {
            return;
        }
        let now = now_ms();
        let ask = self.looking && now - self.open_at >= OPEN_MS;
        if self.search.is_none() && (ask || now - self.local_at >= LOCAL_MS) {
            self.search(Search {
                ask,
                ..Search::default()
            });
        }
        self.reader.pump();
        self.reader.read_changed(&self.rows);
        if self.looking {
            self.reader.read_old(&self.rows, now);
        }
        // Ended ones may have stayed long enough.
        self.draw_soon();
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::super::{Options, Output, Tools};
    use super::*;
    use crate::store::Store;

    #[test]
    fn looks_again_after_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let mut view = Overview::new(Options {
            tools: Tools {
                path: "".into(),
                store: Store::new(dir.path()),
                claude: None,
                rlp: Rc::new(|_, _| Box::pin(async { Output::default() })),
            },
            cache: dir.path().join("cache"),
            memory: None,
        });
        // Not before the host told what the window is.
        view.tick();
        assert!(view.search.is_none());
        view.local_at = now_ms();
        view.open_at = now_ms();
        view.looking = true;
        view.tick();
        assert!(view.search.is_none());
        view.open_at -= OPEN_MS;
        view.tick();
        assert!(view.search.take().is_some_and(|search| search.ask));
        view.looking = false;
        view.local_at -= LOCAL_MS;
        view.tick();
        assert!(view.search.is_some_and(|search| !search.ask));
        assert_eq!(view.jobs.len(), 2);
    }
}
