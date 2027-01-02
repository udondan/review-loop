//! What git says of a checkout.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// A worktree of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tree {
    pub path: PathBuf,
    pub head: Option<String>,
    /// None where the head is detached.
    pub branch: Option<String>,
    /// Whether its folder was removed.
    pub gone: bool,
}

/// The worktrees of `git worktree list --porcelain`.
pub fn parse_worktrees(text: &str) -> Vec<Tree> {
    let mut trees = Vec::new();
    for block in text.replace('\r', "").split("\n\n") {
        let mut tree = Tree::default();
        let mut bare = false;
        for line in block.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "worktree" => tree.path = value.into(),
                "HEAD" => tree.head = Some(value.to_owned()),
                "branch" => {
                    tree.branch = Some(
                        value
                            .strip_prefix("refs/heads/")
                            .unwrap_or(value)
                            .to_owned(),
                    );
                }
                "bare" => bare = true,
                "prunable" => tree.gone = true,
                _ => {}
            }
        }
        if !bare && !tree.path.as_os_str().is_empty() {
            trees.push(tree);
        }
    }
    trees
}

/// The repositories on GitHub of `git remote -v`, in lower case, by remote:
/// where each fetches from with `direction` `(fetch)`, where it pushes to with
/// `(push)`.
pub fn parse_remotes(text: &str, direction: &str) -> BTreeMap<String, String> {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|@|//)github\.com[/:]([^/:]+)/([^/]+?)(?:\.git)?/?$")
            .expect("a valid pattern")
    });
    let mut found = BTreeMap::new();
    for line in text.lines().filter(|line| line.ends_with(direction)) {
        let mut words = line.split_whitespace();
        let (Some(name), Some(url)) = (words.next(), words.next()) else {
            continue;
        };
        if let Some(parts) = URL.captures(url) {
            let repo = format!("{}/{}", &parts[1], &parts[2]).to_lowercase();
            found.entry(name.to_owned()).or_insert(repo);
        }
    }
    found
}

/// The remote each branch pushes to, from `for-each-ref` with a tab between.
pub fn parse_push_remotes(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("refs/heads/")?.split_once('\t'))
        .filter(|(branch, remote)| !branch.is_empty() && !remote.is_empty())
        .map(|(branch, remote)| (branch.to_owned(), remote.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktrees_also_detached_bare_and_removed_ones() {
        let got = parse_worktrees(
            "worktree /app\nHEAD a\nbranch refs/heads/feat/x\n\nworktree /b\nHEAD b\ndetached\n\n\
             worktree /c\nbare\n\nworktree /d\nHEAD d\nbranch refs/heads/d\n\
             prunable gitdir file points to non-existent location\n",
        );
        let got: Vec<_> = got
            .iter()
            .map(|t| (t.path.to_str().unwrap(), t.branch.as_deref(), t.gone))
            .collect();
        assert_eq!(
            got,
            [
                ("/app", Some("feat/x"), false),
                ("/b", None, false),
                ("/d", Some("d"), true)
            ]
        );
    }

    #[test]
    fn parses_where_branches_push_to() {
        let got = parse_push_remotes("refs/heads/x\torigin\nrefs/heads/y\t\nz\n");
        assert_eq!(got, [("x".to_owned(), "origin".to_owned())].into());
    }

    #[test]
    fn parses_remotes_of_github_only() {
        let got = parse_remotes(
            "origin\tgit@github.com:Me/App.git (fetch)\nup\thttps://github.com/org/app (fetch)\n\
             x\thttps://gitlab.com/a/b (fetch)\ny\thttps://notgithub.com/a/b (fetch)\n\
             up\thttps://github.com/me/app (push)\nz (fetch)\n(fetch)\n",
            "(fetch)",
        );
        let got: Vec<_> = got.iter().map(|(k, v)| format!("{k} {v}")).collect();
        assert_eq!(got, ["origin me/app", "up org/app"]);
    }
}
