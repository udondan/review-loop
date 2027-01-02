//! The checkout `rlp` runs in.

use std::path::Path;

use tokio::process::Command;

use crate::config::active::{git_dir, has_remote};
use crate::pr_ref::PrRef;

/// The variables by which git finds a repository; a git hook sets them, but
/// the checkout here is found from the directory.
pub(crate) const GIT_VARS: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];

/// The commit checked out at `cwd`, if that is a checkout of `branch` of the
/// repository of `pr`.
pub async fn head(cwd: &Path, pr: &PrRef, branch: &str) -> Option<String> {
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    if !git_dir(root).is_some_and(|dir| has_remote(&dir, pr)) {
        return None;
    }
    let mut git = Command::new("git");
    for var in GIT_VARS {
        git.env_remove(var);
    }
    let output = git
        .arg("-C")
        .arg(root)
        // `--symbolic-full-name` applies to the arguments after it; a tag of
        // the same name would make a short name ambiguous.
        .args(["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"])
        .output()
        .await
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let (sha, local) = (lines.next()?, lines.next()?);
    (local.strip_prefix("refs/heads/") == Some(branch)).then(|| sha.to_owned())
}
