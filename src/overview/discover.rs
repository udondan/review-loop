//! Finds the worktrees, sessions and pull requests of a window.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::{LocalBoxFuture, join_all};
use serde::Deserialize;
use tokio::process::Command;

use super::ask::Output;
use super::git::{parse_push_remotes, parse_remotes, parse_worktrees};
use super::read::now_ms;
use super::window::{Claude, OpenPull, Repo, Work};
use crate::store::Store;

/// How long a program may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Runs rlp with arguments in a directory.
pub type Rlp = Rc<dyn Fn(Vec<String>, PathBuf) -> LocalBoxFuture<'static, Output>>;

/// What the overview reads with.
#[derive(Clone)]
pub struct Tools {
    /// The `PATH` to find git, gh and ps in.
    pub path: OsString,
    pub store: Store,
    /// The directory of Claude Code, which notes its running sessions there.
    pub claude: Option<PathBuf>,
    pub rlp: Rlp,
}

impl std::fmt::Debug for Tools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tools")
            .field("path", &self.path)
            .field("store", &self.store)
            .field("claude", &self.claude)
            .finish_non_exhaustive()
    }
}

/// The parent of each process.
pub type Parents = HashMap<u32, u32>;

/// What was found of a window.
#[derive(Debug, Default)]
pub struct Found {
    pub repos: Vec<Repo>,
    pub work: Work,
    pub parents: Parents,
}

/// The path as the disk spells it: macOS takes ~/code for ~/Code. Windows
/// puts a prefix before it, which git does not know.
fn real(path: &Path) -> PathBuf {
    let Ok(found) = fs::canonicalize(path) else {
        return path.to_owned();
    };
    let text = found.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .map_or(found.clone(), PathBuf::from)
}

/// The first of several directories that exists: a worktree may be gone by now.
pub fn first_dir(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().find(|dir| dir.is_dir()).cloned()
}

impl Tools {
    /// Runs a program; it gets no input.
    async fn run(&self, program: &str, args: &[&str], cwd: Option<&Path>) -> Output {
        let mut command = Command::new(program);
        command
            .args(args)
            .env("PATH", &self.path)
            .kill_on_drop(true);
        command.stdin(std::process::Stdio::null());
        // A git hook that started the editor must not choose the repository.
        for var in crate::app::GIT_VARS {
            command.env_remove(var);
        }
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        match tokio::time::timeout(TIMEOUT, command.output()).await {
            Ok(Ok(output)) => Output {
                code: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            _ => Output::default(),
        }
    }

    /// Finds the repositories of `folders`, and who works on what.
    pub async fn discover(self, folders: Vec<PathBuf>) -> Found {
        let (repos, parents) = tokio::join!(self.repos(&folders), self.parents());
        let running = self.running(parents.as_ref());
        let mut uses = self.store.uses();
        for used in &mut uses {
            used.directory = real(&used.directory);
        }
        Found {
            repos,
            work: Work {
                uses,
                running,
                now: now_ms(),
            },
            parents: parents.unwrap_or_default(),
        }
    }

    /// The repositories of the folders, each once, with their worktrees and
    /// remotes.
    async fn repos(&self, folders: &[PathBuf]) -> Vec<Repo> {
        let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let dirs = join_all(folders.iter().map(|folder| async move {
            let got = self.run("git", &args, Some(folder)).await;
            (got.code == Some(0)).then(|| (real(Path::new(got.stdout.trim())), folder))
        }));
        let mut found = BTreeMap::new();
        for (git_dir, folder) in dirs.await.into_iter().flatten() {
            found.entry(git_dir).or_insert(folder);
        }
        join_all(found.into_iter().map(|(git_dir, folder)| async move {
            let cwd = Some(folder.as_path());
            let format = "--format=%(refname)%09%(push:remotename)";
            let push = ["for-each-ref", format, "refs/heads"];
            let (trees, remotes, push) = tokio::join!(
                self.run("git", &["worktree", "list", "--porcelain"], cwd),
                self.run("git", &["remote", "-v"], cwd),
                self.run("git", &push, cwd),
            );
            let mut trees = parse_worktrees(&trees.stdout);
            for tree in &mut trees {
                tree.path = real(&tree.path);
            }
            Repo {
                git_dir,
                root: folder.clone(),
                trees,
                remotes: parse_remotes(&remotes.stdout, "(fetch)"),
                targets: parse_remotes(&remotes.stdout, "(push)"),
                push: parse_push_remotes(&push.stdout),
                prs: Vec::new(),
            }
        }))
        .await
    }

    /// The parent of each process, or None where that can't be told, as
    /// without `ps`.
    async fn parents(&self) -> Option<Parents> {
        let got = self.run("ps", &["-axo", "pid=,ppid="], None).await;
        let pair = |line: &str| {
            let mut ids = line.split_whitespace().map(str::parse);
            Some((ids.next()?.ok()?, ids.next()?.ok()?))
        };
        (got.code == Some(0)).then(|| got.stdout.lines().filter_map(pair).collect())
    }

    /// The running sessions of Claude Code, as it notes them in files of its
    /// own; None where there are none, or where nobody can tell which still
    /// run. They only make the overview nicer: without them, rlp still tells
    /// which session it ran in.
    fn running(&self, parents: Option<&Parents>) -> Option<Vec<Claude>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Note {
            session_id: String,
            cwd: PathBuf,
            pid: u32,
            name: Option<String>,
            entrypoint: Option<String>,
            status: Option<String>,
        }
        let parents = parents?;
        let files = fs::read_dir(self.claude.as_ref()?.join("sessions")).ok()?;
        let is_note = |file: &PathBuf| {
            let id = file.file_stem().and_then(|name| name.to_str());
            file.extension().is_some_and(|e| e == "json")
                && id.is_some_and(|id| id.parse::<u32>().is_ok())
        };
        let files = files.flatten().map(|file| file.path()).filter(is_note);
        let files: Vec<_> = files.collect();
        let note = |file: &PathBuf| {
            let note: Note = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
            parents.contains_key(&note.pid).then(|| Claude {
                id: note.session_id,
                name: note.name,
                cwd: real(&note.cwd),
                pid: note.pid,
                entry: note.entrypoint.unwrap_or_default(),
                status: note.status,
            })
        };
        (!files.is_empty()).then(|| files.iter().filter_map(note).collect())
    }

    /// The open pull requests of each repository on GitHub, or None of one
    /// that gh can't tell.
    pub async fn open(
        self,
        repos: Vec<String>,
        cwd: Option<PathBuf>,
    ) -> Vec<(String, Option<Vec<OpenPull>>)> {
        join_all(repos.into_iter().map(|repo| {
            let (tools, cwd) = (&self, cwd.as_deref());
            async move {
                let open = tools.open_of(&repo, cwd).await;
                (repo, open)
            }
        }))
        .await
    }

    async fn open_of(&self, repo: &str, cwd: Option<&Path>) -> Option<Vec<OpenPull>> {
        #[derive(Deserialize)]
        struct Owner {
            login: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Pull {
            number: u64,
            title: String,
            head_ref_name: String,
            head_ref_oid: String,
            // None once the fork is gone.
            head_repository_owner: Option<Owner>,
        }
        let fields = "number,title,headRefName,headRefOid,headRepositoryOwner";
        let args = [
            "pr", "list", "-R", repo, "--state", "open", "--limit", "200", "--json", fields,
        ];
        let got = self.run("gh", &args, cwd).await;
        let pulls: Vec<Pull> = serde_json::from_str(&got.stdout).ok()?;
        let pulls = pulls.into_iter().map(|pull| OpenPull {
            pr: format!("{repo}#{}", pull.number),
            title: pull.title,
            branch: pull.head_ref_name,
            head: pull.head_ref_oid,
            owner: pull
                .head_repository_owner
                .map_or_else(String::new, |o| o.login),
        });
        Some(pulls.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn finds_the_running_sessions_claude_code_notes() {
        let dir = tempfile::tempdir().unwrap();
        let tools = Tools {
            path: OsString::new(),
            store: Store::new(dir.path()),
            claude: Some(dir.path().to_owned()),
            rlp: Rc::new(|_, _| Box::pin(async { Output::default() })),
        };
        assert!(format!("{tools:?}").contains("Tools"));
        let parents = Parents::from([(1, 0)]);
        assert_eq!(tools.running(Some(&parents)), None);
        let sessions = dir.path().join("sessions");
        fs::create_dir(&sessions).unwrap();
        assert_eq!(tools.running(Some(&parents)), None);
        let write = |name: &str, text: String| fs::write(sessions.join(name), text).unwrap();
        let note = |id: &str, pid: u32| {
            serde_json::json!({ "sessionId": id, "cwd": dir.path(), "pid": pid, "name": "A", "status": "busy" }).to_string()
        };
        write("1.json", note("a", 1));
        write("2.json", note("b", 2));
        write("3.json", "{".into());
        write("x.json", note("c", 1));
        let got = tools.running(Some(&parents)).unwrap();
        let ids: Vec<_> = got.iter().map(|c| (c.id.as_str(), c.pid)).collect();
        assert_eq!(ids, [("a", 1)]);
        assert_eq!(got[0].cwd, real(dir.path()));
        // Without a list of processes, nobody can tell which still run.
        assert_eq!(tools.running(None), None);

        let dirs = [dir.path().join("gone"), dir.path().to_owned()];
        assert_eq!(first_dir(&dirs).as_deref(), Some(dir.path()));
        assert_eq!(real(&dirs[0]), dirs[0]);
        // There is no gh.
        let open = tools.open(vec!["a/b".into()], None).await;
        assert_eq!(open, [("a/b".to_owned(), None)]);
    }
}
