//! The sessions of this runner. They live in memory only, for as long as the runner runs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::task::JoinSet;

use crate::agents::ClaudeSession;

/// The running sessions by their id. Clones share the same sessions.
#[derive(Debug, Default, Clone)]
pub(crate) struct Sessions {
    inner: Arc<Mutex<Inner>>,
}

/// The sessions, and whether the runner stops and takes no new ones.
#[derive(Debug, Default)]
struct Inner {
    by_id: HashMap<String, ClaudeSession>,
    closed: bool,
}

impl Sessions {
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
    /// until all have stopped.
    pub(crate) async fn stop_all(&self) {
        let mut stopping: JoinSet<()> = self.close().into_iter().map(ClaudeSession::stop).collect();
        while stopping.join_next().await.is_some() {}
    }

    /// Takes no new sessions, removes every session and returns them.
    fn close(&self) -> Vec<ClaudeSession> {
        let mut inner = self.lock();
        inner.closed = true;
        inner.by_id.drain().map(|(_, session)| session).collect()
    }

    /// Locks the sessions. A panic while the lock was held leaves the map usable, so a poisoned
    /// lock is used as it is.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
