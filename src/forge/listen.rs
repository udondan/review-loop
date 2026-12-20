//! A wake-up call for `watch`: something happened on the pull request, so
//! it is worth looking again before the next regular poll.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Notify;
use tokio::task::AbortHandle;

/// Wakes `watch` up when the forge tells of a change of the pull request.
/// The change itself is read by the next poll: a wake-up only says when.
#[derive(Debug)]
pub struct Listener {
    wake: Arc<Notify>,
    /// Why it stopped listening, until [`Listener::stopped`] takes it.
    stopped: Arc<Mutex<Option<String>>>,
    task: Option<AbortHandle>,
}

impl Listener {
    /// A listener that never wakes anyone, because of `reason`.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            wake: Arc::default(),
            stopped: Arc::new(Mutex::new(Some(reason.into()))),
            task: None,
        }
    }

    /// Runs `listen` in a task of its own. It is handed the [`Notify`] to
    /// wake `watch` with, and returns why it stopped for good; that wakes
    /// `watch` too, so it learns of it.
    pub fn spawn<L, F>(listen: L) -> Self
    where
        L: FnOnce(Arc<Notify>) -> F,
        F: Future<Output = String> + Send + 'static,
    {
        let wake = Arc::new(Notify::new());
        let stopped = Arc::new(Mutex::new(None));
        let run = listen(Arc::clone(&wake));
        let (keep, done) = (Arc::clone(&stopped), Arc::clone(&wake));
        let task = tokio::spawn(async move {
            let reason = run.await;
            *keep.lock().unwrap_or_else(PoisonError::into_inner) = Some(reason);
            done.notify_one();
        });
        Self {
            wake,
            stopped,
            task: Some(task.abort_handle()),
        }
    }

    /// What wakes `watch` up.
    pub fn wake(&self) -> &Notify {
        &self.wake
    }

    /// Why it stopped listening, once: `None` while it listens, and after
    /// the reason was taken.
    pub fn stopped(&self) -> Option<String> {
        self.stopped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unavailable_listener_says_why_once() {
        let listener = Listener::unavailable("not here");
        assert_eq!(listener.stopped().as_deref(), Some("not here"));
        assert_eq!(listener.stopped(), None);
    }

    #[tokio::test]
    async fn a_listener_wakes_and_tells_why_it_stopped() {
        let listener = Listener::spawn(|_| async move { "done".to_owned() });
        listener.wake().notified().await;
        assert_eq!(listener.stopped().as_deref(), Some("done"));
    }

    #[tokio::test]
    async fn dropping_a_listener_ends_its_task() {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let listener = Listener::spawn(|_| async move {
            // Holds `tx` until the task ends.
            let _tx = tx;
            std::future::pending::<String>().await
        });
        tokio::task::yield_now().await;
        drop(listener);
        assert!(rx.await.is_err());
    }
}
