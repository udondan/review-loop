//! The active bots: the bots `ready` waits for and `request` asks, when no
//! `--bot` names them. They come from the first of these that sets
//! `ready.bots`:
//!
//! 1. the file `review-loop.toml` in the git directory of the checkout the
//!    command runs in, which all its worktrees share, if one of its remotes
//!    is the repository of the pull request,
//! 2. the user configuration,
//! 3. the configuration as loaded.
//!
//! `rlp gate` reads no local file, and the repository configuration of the
//! base branch overrides the user configuration there.
//!
//! The files are read again each time, so a running `watch` sees a change
//! at its next poll. An empty set leaves the choice to `ready` and
//! `request`: the bots that took part, and those configured as required.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use toml::Table;

use crate::pr_ref::PrRef;

/// The name of the file in the git directory of a checkout.
pub const LOCAL_FILE: &str = "review-loop.toml";

/// Where the active bots come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The file in the git directory of the checkout.
    Local,
    /// The user configuration.
    User,
    /// The repository configuration of the base branch, for `rlp gate`.
    Repo,
    /// Nothing sets them.
    Default,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::User => "user",
            Self::Repo => "repo",
            Self::Default => "default",
        }
    }
}

/// The active bots and where they come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Active {
    /// The bots, by name. Empty: none is chosen.
    pub bots: Vec<String>,
    pub source: Source,
}

/// The files the active bots are read from.
#[derive(Debug, Clone, Default)]
pub struct Files {
    /// The git directory shared by the worktrees of the checkout.
    pub git_dir: Option<PathBuf>,
    /// The user configuration.
    pub user: Option<PathBuf>,
    /// Where `ready.bots` of the loaded configuration comes from, if it
    /// is set there and in neither file.
    pub loaded: Option<Source>,
}

impl Files {
    /// The file in the git directory of the checkout, if there is one.
    pub fn local(&self) -> Option<PathBuf> {
        self.git_dir.as_ref().map(|dir| dir.join(LOCAL_FILE))
    }

    /// The active bots for `pr`, or for the checkout itself without one.
    /// `loaded` is `ready.bots` of the loaded configuration.
    pub fn active(&self, loaded: &[String], pr: Option<&PrRef>) -> Result<Active> {
        if let Some(dir) = &self.git_dir
            && pr.is_none_or(|pr| has_remote(dir, pr))
            && let Some(bots) = read_local(&dir.join(LOCAL_FILE))?
        {
            return Ok(Active {
                bots,
                source: Source::Local,
            });
        }
        if let Some(user) = &self.user
            && let Some(bots) = read_bots(user)?
        {
            return Ok(Active {
                bots,
                source: Source::User,
            });
        }
        Ok(match self.loaded {
            Some(source) if !loaded.is_empty() => Active {
                bots: loaded.to_vec(),
                source,
            },
            _ => Active {
                bots: Vec::new(),
                source: Source::Default,
            },
        })
    }
}

/// Reads the file in the git directory, which may only set `ready.bots`.
pub(crate) fn read_local(path: &Path) -> Result<Option<Vec<String>>> {
    let Some(table) = super::read(path, false)? else {
        return Ok(None);
    };
    let only_bots = table.iter().all(|(key, value)| {
        key == "ready"
            && value
                .as_table()
                .is_some_and(|t| t.keys().all(|k| k == "bots"))
    });
    if !only_bots {
        bail!("{}: only ready.bots can be set there", path.display());
    }
    ready_bots(&table, path)
}

/// `ready.bots` of the configuration file at `path`, if it sets them.
pub(crate) fn read_bots(path: &Path) -> Result<Option<Vec<String>>> {
    match super::read(path, false)? {
        Some(table) => ready_bots(&table, path),
        None => Ok(None),
    }
}

/// `ready.bots` of `table`, read from `path`.
fn ready_bots(table: &Table, path: &Path) -> Result<Option<Vec<String>>> {
    let Some(bots) = table.get("ready").and_then(|r| r.get("bots")) else {
        return Ok(None);
    };
    let bots = bots
        .clone()
        .try_into()
        .with_context(|| format!("{}: ready.bots must be a list of names", path.display()))?;
    Ok(Some(bots))
}

/// The git directory that the worktrees of the checkout at `root` share.
pub(crate) fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    // A worktree or submodule: `.git` names its own git directory, and
    // `commondir` there the shared one.
    let text = fs::read_to_string(&dot).ok()?;
    let own = root.join(text.strip_prefix("gitdir:")?.trim());
    let dir = match fs::read_to_string(own.join("commondir")) {
        Ok(common) => own.join(common.trim()),
        Err(_) => own,
    };
    // `commondir` names it from the worktree's own directory, by `..`.
    Some(dir.canonicalize().unwrap_or(dir))
}

/// Whether one of the remotes in the git directory `dir` is the repository
/// of `pr`.
pub(crate) fn has_remote(dir: &Path, pr: &PrRef) -> bool {
    let Ok(text) = fs::read_to_string(dir.join("config")) else {
        return false;
    };
    // Only the `url` of a `[remote "..."]` section names a remote; a
    // submodule has one too.
    let mut in_remote = false;
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('[') {
                in_remote = line.starts_with("[remote ");
                return None;
            }
            let (key, value) = line.split_once('=')?;
            (in_remote && key.trim() == "url").then(|| value.trim())
        })
        .filter_map(repository)
        .any(|(owner, repo)| {
            owner.eq_ignore_ascii_case(pr.owner()) && repo.eq_ignore_ascii_case(pr.repo())
        })
}

/// The owner and name of the repository at the remote `url`, such as
/// `https://github.com/owner/repo.git` or `git@github.com:owner/repo`.
fn repository(url: &str) -> Option<(&str, &str)> {
    let path = url.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.rsplit(['/', ':']);
    let repo = parts.next().filter(|s| !s.is_empty())?;
    let owner = parts.next().filter(|s| !s.is_empty())?;
    Some((owner, repo))
}

/// Writes `bots` as `ready.bots` to the file at `path`, keeping the rest of
/// it, comments included. `None` removes the key; a file left empty that
/// only `rlp` writes, `local`, is removed.
pub fn write(path: &Path, bots: Option<&[String]>, local: bool) -> Result<()> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("can't read {}", path.display())),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .with_context(|| format!("can't parse {}", path.display()))?;
    match bots {
        Some(bots) => {
            let ready = doc
                .entry("ready")
                .or_insert_with(|| {
                    let mut table = toml_edit::Table::new();
                    table.set_implicit(true);
                    toml_edit::Item::Table(table)
                })
                .as_table_like_mut()
                .with_context(|| format!("{}: ready is no table", path.display()))?;
            let list: toml_edit::Array = bots.iter().map(String::as_str).collect();
            ready.insert("bots", toml_edit::value(list));
        }
        None => {
            if let Some(ready) = doc.get_mut("ready").and_then(|r| r.as_table_like_mut()) {
                ready.remove("bots");
                if ready.is_empty() {
                    doc.remove("ready");
                }
            }
        }
    }
    if local && doc.as_table().is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result.context(format!("can't remove {}", path.display())),
        };
    }
    path.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(path, doc.to_string()))
        .context(format!("can't write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn pr(text: &str) -> PrRef {
        text.parse().unwrap()
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// A checkout at `root` with a remote of `url`.
    fn checkout(root: &Path, url: &str) -> PathBuf {
        let git = root.join(".git");
        fs::create_dir_all(&git).unwrap();
        fs::write(
            git.join("config"),
            format!("[remote \"origin\"]\n\turl = {url}\n\tfetch = x\n"),
        )
        .unwrap();
        git
    }

    #[test]
    fn finds_the_shared_git_directory() {
        let dir = TempDir::new().unwrap();
        let main = dir.path().join("main");
        let git = checkout(&main, "https://github.com/o/r.git");
        assert_eq!(git_dir(&main), Some(git.clone()));

        let tree = dir.path().join("tree");
        fs::create_dir_all(git.join("worktrees/tree")).unwrap();
        fs::write(git.join("worktrees/tree/commondir"), "../..\n").unwrap();
        fs::create_dir_all(&tree).unwrap();
        let own = git.join("worktrees/tree");
        fs::write(tree.join(".git"), format!("gitdir: {}\n", own.display())).unwrap();
        assert_eq!(git_dir(&tree), Some(git.canonicalize().unwrap()));

        // A submodule has no common directory of its own.
        let sub = dir.path().join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join(".git"), "gitdir: ../main/.git/modules/sub\n").unwrap();
        // A git directory that can't be resolved stays as it is named.
        assert_eq!(git_dir(&sub), Some(sub.join("../main/.git/modules/sub")));

        let none = dir.path().join("none");
        fs::create_dir_all(&none).unwrap();
        assert_eq!(git_dir(&none), None);
        fs::write(none.join(".git"), "nonsense").unwrap();
        assert_eq!(git_dir(&none), None);
    }

    #[test]
    fn reads_the_repository_of_a_remote() {
        for url in [
            "https://github.com/o/r.git",
            "https://github.com/o/r/",
            "git@github.com:o/r.git",
            "ssh://git@ghe.example/o/r",
        ] {
            assert_eq!(repository(url), Some(("o", "r")), "{url}");
        }
        assert_eq!(repository("r"), None);
        assert_eq!(repository("/r"), None);
    }

    #[test]
    fn names_the_sources() {
        let names =
            [Source::Local, Source::User, Source::Repo, Source::Default].map(Source::as_str);
        assert_eq!(names, ["local", "user", "repo", "default"]);
    }

    #[test]
    fn the_first_file_that_sets_them_counts() {
        let dir = TempDir::new().unwrap();
        let git = checkout(dir.path(), "git@github.com:Octo/Repo.git");
        let user = dir.path().join("config.toml");
        let files = Files {
            git_dir: Some(git.clone()),
            user: Some(user.clone()),
            loaded: Some(Source::Repo),
        };
        let pull = pr("octo/repo#1");
        let default = Active {
            bots: Vec::new(),
            source: Source::Default,
        };
        assert_eq!(files.active(&[], Some(&pull)).unwrap(), default);
        assert_eq!(
            files.active(&names(&["a"]), Some(&pull)).unwrap(),
            Active {
                bots: names(&["a"]),
                source: Source::Repo
            }
        );

        fs::write(&user, "llm.model = \"m\"\n").unwrap();
        assert_eq!(files.active(&[], Some(&pull)).unwrap(), default);
        fs::write(&user, "ready.bots = [\"b\"]\n").unwrap();
        let from_user = Active {
            bots: names(&["b"]),
            source: Source::User,
        };
        assert_eq!(files.active(&[], Some(&pull)).unwrap(), from_user);

        fs::write(git.join(LOCAL_FILE), "[ready]\nbots = [\"c\", \"d\"]\n").unwrap();
        let local = Active {
            bots: names(&["c", "d"]),
            source: Source::Local,
        };
        assert_eq!(files.active(&[], Some(&pull)).unwrap(), local);
        assert_eq!(files.active(&[], None).unwrap(), local);
        // Another repository leaves the file of the checkout out.
        assert_eq!(
            files.active(&[], Some(&pr("octo/other#1"))).unwrap(),
            from_user
        );
        fs::remove_file(git.join("config")).unwrap();
        assert_eq!(files.active(&[], Some(&pull)).unwrap(), from_user);
        assert_eq!(Files::default().active(&[], None).unwrap(), default);
    }

    #[test]
    fn the_local_file_only_sets_the_bots() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(LOCAL_FILE);
        assert_eq!(read_local(&path).unwrap(), None);
        for text in [
            "llm.model = \"m\"",
            "ready.waive_label = \"x\"",
            "ready = 1",
        ] {
            fs::write(&path, text).unwrap();
            let err = read_local(&path).unwrap_err();
            assert!(
                format!("{err:#}").contains("only ready.bots can be set there"),
                "{err:#}"
            );
        }
        fs::write(&path, "ready.bots = \"codex\"").unwrap();
        let err = read_local(&path).unwrap_err();
        assert!(
            format!("{err:#}").contains("ready.bots must be a list of names"),
            "{err:#}"
        );
        fs::write(&path, "").unwrap();
        assert_eq!(read_local(&path).unwrap(), None);
    }

    #[test]
    fn writes_the_bots_and_keeps_the_rest() {
        let dir = TempDir::new().unwrap();
        let user = dir.path().join("deep/config.toml");
        write(&user, Some(&names(&["codex"])), false).unwrap();
        assert_eq!(
            fs::read_to_string(&user).unwrap(),
            "[ready]\nbots = [\"codex\"]\n"
        );

        let text = "# Mine.\n[llm]\nmodel = \"m\" # The model.\n\n[ready]\nwaive_label = \"x\"\n";
        fs::write(&user, text).unwrap();
        write(&user, Some(&names(&["a", "b"])), false).unwrap();
        let written = fs::read_to_string(&user).unwrap();
        assert!(written.starts_with("# Mine.\n[llm]\nmodel = \"m\" # The model.\n"));
        let table: Table = written.parse().unwrap();
        assert_eq!(ready_bots(&table, &user).unwrap(), Some(names(&["a", "b"])));
        write(&user, None, false).unwrap();
        assert_eq!(fs::read_to_string(&user).unwrap(), text);

        // A dotted key is a table too.
        fs::write(&user, "ready.waive_label = \"x\"\n").unwrap();
        write(&user, Some(&names(&["a"])), false).unwrap();
        write(&user, None, false).unwrap();
        assert_eq!(
            fs::read_to_string(&user).unwrap(),
            "ready.waive_label = \"x\"\n"
        );
        write(&user, Some(&names(&["a"])), false).unwrap();
        fs::write(&user, "ready.bots = [\"a\"]\n").unwrap();
        write(&user, None, false).unwrap();
        assert_eq!(fs::read_to_string(&user).unwrap(), "");

        let local = dir.path().join(LOCAL_FILE);
        write(&local, Some(&names(&["a"])), true).unwrap();
        assert_eq!(read_local(&local).unwrap(), Some(names(&["a"])));
        write(&local, None, true).unwrap();
        assert!(!local.exists());
        write(&local, None, true).unwrap();

        fs::write(&user, "ready = 1\n").unwrap();
        let err = write(&user, Some(&names(&["a"])), false).unwrap_err();
        assert!(format!("{err:#}").contains("ready is no table"), "{err:#}");
        fs::write(&user, "[").unwrap();
        assert!(write(&user, None, false).is_err());
        assert!(write(dir.path(), None, false).is_err());
    }
}
