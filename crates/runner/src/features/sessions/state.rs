//! The sessions of this runner. They live in memory only, for as long as the runner runs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;
use tokio::task::JoinSet;

use crate::agents::ClaudeSession;

/// The running sessions by their id. Clones share the same sessions.
#[derive(Debug, Default, Clone)]
pub(crate) struct Sessions {
    shared: Arc<Shared>,
}

/// The state behind [`Sessions`], and the signal that the last start in progress has ended.
#[derive(Debug, Default)]
struct Shared {
    inner: Mutex<Inner>,
    starts_ended: Notify,
}

/// The sessions, how many starts are in progress, and whether the runner stops and takes no
/// new ones.
#[derive(Debug, Default)]
struct Inner {
    by_id: HashMap<String, ClaudeSession>,
    starting: usize,
    closed: bool,
}

/// Marks one start of a session as in progress until it is dropped. [`Sessions::stop_all`]
/// waits until every permit is dropped, so a session that is still starting is never left
/// behind.
#[derive(Debug)]
pub(super) struct StartPermit {
    sessions: Sessions,
}

impl Sessions {
    /// Allows one session to start, or `None` once [`Sessions::stop_all`] has begun.
    pub(super) fn begin_start(&self) -> Option<StartPermit> {
        let mut inner = self.lock();
        if inner.closed {
            return None;
        }
        inner.starting += 1;
        Some(StartPermit {
            sessions: self.clone(),
        })
    }

    /// Keeps a started session under `id`. Once [`Sessions::stop_all`] has begun, it keeps
    /// nothing and hands the session back, so the caller can stop it.
    pub(super) fn insert(&self, id: String, session: ClaudeSession) -> Result<(), ClaudeSession> {
        let mut inner = self.lock();
        if inner.closed {
            return Err(session);
        }
        inner.by_id.insert(id, session);
        Ok(())
    }

    /// Forgets the session under `id`, for example because its agent has exited.
    pub(super) fn remove(&self, id: &str) {
        self.lock().by_id.remove(id);
    }

    /// Takes no new sessions from now on, then stops every session at the same time and waits
    /// until all have stopped and every start in progress has ended.
    pub(crate) async fn stop_all(&self) {
        let stopping: JoinSet<()> = self.close().into_iter().map(ClaudeSession::stop).collect();
        tokio::join!(stopping.join_all(), self.wait_for_starts());
    }

    /// Takes no new sessions, removes every session and returns them.
    fn close(&self) -> Vec<ClaudeSession> {
        let mut inner = self.lock();
        inner.closed = true;
        inner.by_id.drain().map(|(_, session)| session).collect()
    }

    /// Waits until no start is in progress.
    async fn wait_for_starts(&self) {
        loop {
            let ended = self.shared.starts_ended.notified();
            if self.lock().starting == 0 {
                return;
            }
            ended.await;
        }
    }

    /// Locks the sessions. A panic while the lock was held leaves the map usable, so a poisoned
    /// lock is used as it is.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.shared
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for StartPermit {
    fn drop(&mut self) {
        let mut inner = self.sessions.lock();
        inner.starting -= 1;
        if inner.starting == 0 {
            self.sessions.shared.starts_ended.notify_waiters();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn stop_all_waits_for_starts_in_progress_and_refuses_new_ones() {
        let sessions = Sessions::default();
        let permit = sessions.begin_start().unwrap();
        let stopping = sessions.stop_all();
        tokio::pin!(stopping);

        let finished_early = timeout(Duration::ZERO, &mut stopping).await.is_ok();
        let refused = sessions.begin_start().is_none();
        drop(permit);

        assert!(!finished_early);
        assert!(refused);
        timeout(Duration::from_secs(10), stopping).await.unwrap();
    }
}
