//! Where sessions run and files lie.

use std::path::{Component, Path, PathBuf};

use super::discover::Parents;
use super::window::Session;

/// Where a session runs, in a word, or None for a chat of this window, which
/// the process `host` started.
pub(super) fn place_of(session: &Session, parents: &Parents, host: Option<u32>) -> Option<String> {
    let place = match session.pid {
        _ if session.agent != "claude" => &session.agent,
        None => "not running",
        Some(pid) if host.is_some() && parents.get(&pid).copied() == host => return None,
        Some(_) if session.entry == "cli" => "terminal",
        Some(_) => "other window",
    };
    Some(place.to_owned())
}

/// The process `pid` and those above it.
pub(super) fn above(pid: Option<u32>, parents: &Parents) -> Vec<u32> {
    let mut all = Vec::new();
    let mut next = pid;
    while let Some(pid) = next.filter(|pid| *pid > 1 && !all.contains(pid)) {
        all.push(pid);
        next = parents.get(&pid).copied();
    }
    all
}

/// The file `path` of a worktree, if it is there. The path comes from GitHub
/// and must not lead out of it, also not through a link.
pub(super) fn file_in(tree: &Path, path: &str) -> Option<PathBuf> {
    let is_plain = |part| matches!(part, Component::Normal(_));
    let file = tree.join(path);
    let (real, root) = (file.canonicalize().ok()?, tree.canonicalize().ok()?);
    let is_inside = Path::new(path).components().all(is_plain) && real.starts_with(root);
    (is_inside && real.is_file()).then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_where_a_session_runs() {
        let parents = Parents::from([(10, 5), (5, 3), (3, 1), (7, 7)]);
        let session = |agent: &str, pid, entry: &str| Session {
            agent: agent.into(),
            pid,
            entry: entry.into(),
            ..Session::default()
        };
        let place = |session| place_of(&session, &parents, Some(5));
        assert_eq!(place(session("codex", None, "")).as_deref(), Some("codex"));
        let gone = place(session("claude", None, ""));
        assert_eq!(gone.as_deref(), Some("not running"));
        assert_eq!(place(session("claude", Some(10), "")), None);
        let cli = place(session("claude", Some(5), "cli"));
        assert_eq!(cli.as_deref(), Some("terminal"));
        let other = place(session("claude", Some(5), ""));
        assert_eq!(other.as_deref(), Some("other window"));
        assert_eq!(above(Some(10), &parents), [10, 5, 3]);
        assert_eq!(above(Some(7), &parents), [7]);
        assert_eq!(above(None, &parents), [] as [u32; 0]);
    }

    #[test]
    fn a_file_of_a_finding_lies_in_its_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        std::fs::create_dir(&tree).unwrap();
        for file in [dir.path().join("out"), tree.join("in")] {
            std::fs::write(file, "").unwrap();
        }
        assert_eq!(file_in(&tree, "in"), Some(tree.join("in")));
        assert_eq!(file_in(&tree, "../out"), None);
        assert_eq!(file_in(&tree, tree.join("in").to_str().unwrap()), None);
        assert_eq!(file_in(&tree, "gone"), None);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), tree.join("link")).unwrap();
            assert_eq!(file_in(&tree, "link/out"), None);
            let back = file_in(&tree, "link/tree/in");
            assert_eq!(back, Some(tree.join("link/tree/in")));
        }
    }
}
