//! Which pull requests belong to a window: pure functions from what gh, rlp
//! and Claude Code say. Nothing in here runs a program or reads a file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::git::Tree;
use crate::store::Use;

const DAY_MS: i64 = 24 * 3_600_000;

/// An open pull request on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPull {
    pub pr: String,
    pub title: String,
    pub branch: String,
    pub head: String,
    /// Who owns the repository of the branch.
    pub owner: String,
}

/// A repository of the window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Repo {
    pub git_dir: PathBuf,
    /// The folder of the window it was found by.
    pub root: PathBuf,
    pub trees: Vec<Tree>,
    /// The repositories on GitHub that the remotes fetch from and push to,
    /// and the remote each branch pushes to.
    pub remotes: BTreeMap<String, String>,
    pub targets: BTreeMap<String, String>,
    pub push: BTreeMap<String, String>,
    pub prs: Vec<OpenPull>,
}

impl Repo {
    fn has(&self, repo: &str) -> bool {
        self.remotes.values().any(|own| own == repo)
    }
}

/// A running session of Claude Code, as it notes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claude {
    pub id: String,
    pub name: Option<String>,
    pub cwd: PathBuf,
    pub pid: u32,
    /// What started it, such as `cli`.
    pub entry: String,
    pub status: Option<String>,
}

/// Who works on which pull request.
#[derive(Debug, Clone, Default)]
pub struct Work {
    /// What commands of rlp worked on.
    pub uses: Vec<Use>,
    /// The running sessions of Claude Code; None where that can't be told.
    pub running: Option<Vec<Claude>>,
    pub now: i64,
}

/// An agent session that works on a pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub agent: String,
    pub name: Option<String>,
    pub cwd: PathBuf,
    pub running: bool,
    pub pid: Option<u32>,
    pub entry: String,
    pub status: Option<String>,
}

impl Session {
    fn of(claude: &Claude) -> Self {
        Self {
            id: claude.id.clone(),
            agent: "claude".to_owned(),
            name: claude.name.clone(),
            cwd: claude.cwd.clone(),
            running: true,
            pid: Some(claude.pid),
            entry: claude.entry.clone(),
            status: claude.status.clone(),
        }
    }
}

/// A pull request of the window, with what works on it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub pr: String,
    pub title: Option<String>,
    pub branch: Option<String>,
    /// Where rlp runs for it, as its settings may differ by worktree: in the
    /// first of these directories that still exists.
    pub cwd: Vec<PathBuf>,
    pub open: bool,
    /// Whether someone works on it.
    pub live: bool,
    pub trees: Vec<Tree>,
    pub sessions: Vec<Session>,
}

/// The open pull request of a worktree. A branch matches by its name and the
/// owner it is pushed to, so a fork's branch of the same name does not;
/// without a known push remote, any remote's owner will do. A detached head
/// matches by its commit.
pub fn pull_of_tree<'a>(tree: &Tree, repo: &'a Repo) -> Option<&'a OpenPull> {
    let Some(branch) = &tree.branch else {
        return repo
            .prs
            .iter()
            .find(|p| Some(&p.head) == tree.head.as_ref());
    };
    let to = repo
        .push
        .get(branch)
        .and_then(|name| repo.targets.get(name));
    let owns = |repo: &String, owner: &str| {
        repo.split_once('/')
            .is_some_and(|(own, _)| own.eq_ignore_ascii_case(owner))
    };
    repo.prs.iter().find(|p| {
        p.branch == *branch
            && match to {
                Some(to) => owns(to, &p.owner),
                None => repo.targets.values().any(|repo| owns(repo, &p.owner)),
            }
    })
}

/// The worktree a folder is in: the innermost, as worktrees may lie in the
/// main checkout.
fn tree_of<'a>(repos: &'a [Repo], dir: &Path) -> Option<(&'a Repo, &'a Tree)> {
    repos
        .iter()
        .flat_map(|repo| repo.trees.iter().map(move |tree| (repo, tree)))
        .filter(|(_, tree)| dir.starts_with(&tree.path))
        .max_by_key(|(_, tree)| tree.path.components().count())
}

/// The session of a use. Claude Code tells which of its sessions run; of
/// another agent, one that worked within a day counts as running.
fn session_of(used: &Use, work: &Work) -> Option<Session> {
    let session = used.session.as_ref()?;
    let told = work.running.as_ref().filter(|_| session.agent == "claude");
    let found = told.and_then(|running| running.iter().find(|c| c.id == session.id));
    Some(found.map_or_else(
        || Session {
            id: session.id.clone(),
            agent: session.agent.clone(),
            cwd: used.directory.clone(),
            running: told.is_none() && is_young(used, work.now),
            ..Session::default()
        },
        Session::of,
    ))
}

fn is_young(used: &Use, now: i64) -> bool {
    now - used.at.as_millisecond() < DAY_MS
}

/// The rows of a window by their pull request, whatever the case of its name.
#[derive(Default)]
struct Rows(Vec<Row>);

impl Rows {
    fn at(&mut self, pr: &str, root: &Path) -> &mut Row {
        let at = self.0.iter().position(|r| r.pr.eq_ignore_ascii_case(pr));
        let at = at.unwrap_or_else(|| {
            self.0.push(Row {
                pr: pr.to_owned(),
                cwd: vec![root.to_owned()],
                ..Row::default()
            });
            self.0.len() - 1
        });
        &mut self.0[at]
    }

    /// The pull request of each worktree.
    fn add_trees(&mut self, repos: &[Repo]) {
        for repo in repos {
            for tree in repo.trees.iter().filter(|t| !t.gone) {
                if let Some(found) = pull_of_tree(tree, repo) {
                    let row = self.at(&found.pr, &repo.root);
                    row.trees.push(tree.clone());
                    row.cwd = vec![row.trees[0].path.clone(), repo.root.clone()];
                }
            }
        }
    }

    /// The pull requests rlp worked on in a worktree of the window, or of one
    /// of its repositories.
    fn add_uses(&mut self, repos: &[Repo], work: &Work) {
        for used in &work.uses {
            let session = session_of(used, work);
            let dir = session.as_ref().map_or(&used.directory, |s| &s.cwd);
            let name = used.pr.split('#').next().unwrap_or_default().to_lowercase();
            let own = repos.iter().find(|repo| repo.has(&name));
            let Some(repo) = own.or_else(|| tree_of(repos, dir).map(|(repo, _)| repo)) else {
                continue;
            };
            let row = self.at(&used.pr, &repo.root);
            row.live |= session
                .as_ref()
                .map_or_else(|| is_young(used, work.now), |s| s.running);
            if let Some(session) = session {
                add_session(row, session);
            }
        }
    }

    /// A Claude session in the worktree of a pull request works on it, also
    /// before it calls rlp.
    fn add_running(&mut self, repos: &[Repo], running: &[Claude]) {
        for claude in running {
            let Some((_, tree)) = tree_of(repos, &claude.cwd) else {
                continue;
            };
            for row in self.0.iter_mut().filter(|row| row.trees.contains(tree)) {
                add_session(row, Session::of(claude));
                row.live = true;
            }
        }
    }
}

fn add_session(row: &mut Row, session: Session) {
    if row.sessions.iter().all(|s| s.id != session.id) {
        row.sessions.push(session);
    }
}

/// The pull requests of the window, one each, however many worktrees and
/// sessions use it.
pub fn joined(repos: &[Repo], work: &Work) -> Vec<Row> {
    let mut rows = Rows::default();
    rows.add_trees(repos);
    rows.add_uses(repos, work);
    rows.add_running(repos, work.running.as_deref().unwrap_or_default());
    for row in &mut rows.0 {
        let mut known = repos.iter().flat_map(|repo| &repo.prs);
        if let Some(open) = known.find(|open| open.pr.eq_ignore_ascii_case(&row.pr)) {
            row.title = Some(open.title.clone());
            row.branch = Some(open.branch.clone());
            row.open = true;
        }
    }
    rows.0
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn pull(number: u32, branch: &str, owner: &str, head: &str) -> OpenPull {
        OpenPull {
            pr: format!("me/app#{number}"),
            title: format!("PR {number}"),
            branch: branch.into(),
            head: head.into(),
            owner: owner.into(),
        }
    }

    fn tree(path: &str, branch: Option<&str>) -> Tree {
        Tree {
            path: path.into(),
            branch: branch.map(str::to_owned),
            head: Some("x".into()),
            gone: false,
        }
    }

    fn repo(trees: Vec<Tree>, prs: Vec<OpenPull>) -> Repo {
        Repo {
            root: "/app".into(),
            trees,
            prs,
            remotes: [("origin".into(), "me/app".into())].into(),
            targets: [("origin".into(), "me/app".into())].into(),
            ..Repo::default()
        }
    }

    /// A pull request, a directory, a session, its agent, and how many hours ago.
    type Used<'a> = (&'a str, &'a str, Option<&'a str>, &'a str, i64);

    fn work(sessions: Option<&[(&str, &str)]>, uses: &[Used]) -> Work {
        let claude = |&(id, cwd): &(&str, &str)| Claude {
            id: id.into(),
            cwd: cwd.into(),
            ..Claude::default()
        };
        let a_use = |&(pr, directory, id, agent, hours): &Used| Use {
            pr: pr.into(),
            directory: directory.into(),
            session: id.map(|id| crate::store::Session {
                agent: agent.into(),
                id: id.into(),
            }),
            at: Timestamp::from_millisecond(NOW - hours * 3_600_000).unwrap(),
        };
        Work {
            now: NOW,
            running: sessions.map(|all| all.iter().map(claude).collect()),
            uses: uses.iter().map(a_use).collect(),
        }
    }

    fn ids(row: &Row) -> Vec<&str> {
        row.sessions.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn two_sessions_and_a_worktree_on_one_pull_request_make_one_row() {
        let trees = vec![tree("/app", Some("main")), tree("/app/.w/x", Some("x"))];
        let rows = joined(
            &[repo(trees, vec![pull(1, "x", "Me", "h")])],
            &work(
                Some(&[("a", "/app"), ("b", "/app/.w/x/src")]),
                &[
                    ("me/app#1", "/app", Some("a"), "claude", 0),
                    ("Me/App#1", "/app", Some("b"), "claude", 0),
                    ("me/app#1", "/app/.w/x", Some("b"), "claude", 0),
                ],
            ),
        );
        let [row] = &rows[..] else { panic!("{rows:?}") };
        assert_eq!(ids(row), ["a", "b"]);
        assert!(row.open && row.live && row.trees.len() == 1);
        assert_eq!(row.title.as_deref(), Some("PR 1"));
        // rlp runs in the worktree, whose settings may differ.
        assert_eq!(row.cwd, [Path::new("/app/.w/x"), Path::new("/app")]);
    }

    #[test]
    fn a_session_in_the_worktree_counts_without_a_use_once() {
        let trees = vec![tree("/app", Some("main")), tree("/app/.w/x", Some("x"))];
        let rows = joined(
            &[repo(trees, vec![pull(1, "x", "me", "h")])],
            &work(
                Some(&[
                    ("a", "/app/.w/x"),
                    ("b", "/app"),
                    ("c", "/app/.w/x"),
                    ("d", "/"),
                ]),
                &[("me/app#1", "/app", Some("c"), "claude", 0)],
            ),
        );
        assert_eq!(ids(&rows[0]), ["c", "a"]);
    }

    #[test]
    fn work_of_other_projects_stays_out() {
        // Another repository counts from a worktree of the window.
        let rows = joined(
            &[repo(vec![tree("/app", Some("main"))], vec![])],
            &work(
                Some(&[("a", "/other"), ("b", "/app"), ("c", "/app-two")]),
                &[
                    ("me/other#1", "/other", Some("a"), "claude", 0),
                    ("me/lib#2", "/app", Some("b"), "claude", 0),
                    ("me/two#3", "/app-two", Some("c"), "claude", 0),
                    ("me/other#4", "/gone", None, "", 0),
                ],
            ),
        );
        let prs: Vec<_> = rows.iter().map(|r| r.pr.as_str()).collect();
        assert_eq!(prs, ["me/lib#2"]);
    }

    #[test]
    fn is_at_work_while_its_session_runs_or_for_a_day_where_nobody_tells() {
        let repos = [repo(vec![tree("/app", Some("main"))], vec![])];
        let live = |sessions: Option<&[(&str, &str)]>, id, agent, hours| {
            let used = ("me/app#1", "/app", id, agent, hours);
            joined(&repos, &work(sessions, &[used]))[0].live
        };
        let running: Option<&[_]> = Some(&[("a", "/app")]);
        assert!(live(running, Some("a"), "claude", 99));
        assert!(!live(running, Some("b"), "claude", 1));
        assert!(live(None, Some("a"), "claude", 1));
        assert!(!live(None, Some("a"), "claude", 25));
        assert!(live(running, Some("t"), "codex", 1));
        assert!(!live(running, Some("t"), "codex", 25));
        assert!(live(Some(&[]), None, "", 1));
        assert!(!live(Some(&[]), None, "", 25));
    }

    #[test]
    fn a_worktree_without_a_pull_request_and_a_removed_one_add_nothing() {
        let gone = Tree {
            gone: true,
            ..tree("/gone", Some("x"))
        };
        let trees = vec![tree("/app", Some("main")), gone];
        let repos = [repo(trees, vec![pull(1, "x", "me", "h")])];
        assert_eq!(joined(&repos, &work(Some(&[]), &[])), []);
    }

    #[test]
    fn a_branch_matches_by_owner_and_a_detached_head_by_commit() {
        let prs = vec![pull(1, "x", "stranger", "h"), pull(2, "y", "me", "x")];
        let mut at = repo(vec![], prs);
        assert_eq!(pull_of_tree(&tree("/app", Some("x")), &at), None);
        let detached = pull_of_tree(&tree("/app", None), &at);
        assert_eq!(detached.unwrap().pr, "me/app#2");

        at.prs = vec![pull(1, "x", "org", "h")];
        at.targets.insert("up".into(), "org/app".into());
        assert!(pull_of_tree(&tree("/app", Some("x")), &at).is_some());
        at.push.insert("x".into(), "origin".into());
        assert_eq!(pull_of_tree(&tree("/app", Some("x")), &at), None);
        // It fetches from one repository and pushes to another.
        at.targets.insert("origin".into(), "org/app".into());
        assert!(pull_of_tree(&tree("/app", Some("x")), &at).is_some());
    }
}
