//! One `rlp` at a time updates the plugins.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The lock on the folder of the plugins while one `rlp` updates it.
#[derive(Debug)]
pub(super) struct Lock(PathBuf);

impl Lock {
    /// After this long, a lock counts as left behind by an `rlp` that died.
    const STALE: Duration = Duration::from_mins(10);

    /// Takes the lock, or returns `None` while another `rlp` holds it.
    pub(super) fn take(data: &Path) -> Option<Self> {
        let path = data.join("plugin.lock");
        let create = || {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
        };
        if create().is_err() {
            let age = fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())?;
            if age < Self::STALE {
                return None;
            }
            let _ = fs::remove_file(&path);
            create().ok()?;
        }
        Some(Self(path))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_lock_blocks_and_a_stale_one_is_taken() {
        let dir = tempfile::TempDir::new().unwrap();
        let lock = Lock::take(dir.path()).unwrap();
        assert!(Lock::take(dir.path()).is_none());
        drop(lock);
        let path = dir.path().join("plugin.lock");
        let file = fs::File::create(&path).unwrap();
        let old = SystemTime::now() - Lock::STALE - Duration::from_secs(1);
        file.set_modified(old).unwrap();
        assert!(Lock::take(dir.path()).is_some());
        // A folder that can't hold the lock gives none.
        assert!(Lock::take(&dir.path().join("missing")).is_none());
    }
}
