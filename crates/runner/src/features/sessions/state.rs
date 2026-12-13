//! The sessions of this runner. They live in memory only, for as long as the runner runs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::task::JoinSet;

use crate::agents::ClaudeSession;

/// The running sessions by their id. Clones share the same sessions.
#[derive(Debug, Default, Clone)]
pub(crate) struct Sessions {
    by_id: Arc<Mutex<HashMap<String, ClaudeSession>>>,
}

impl Sessions {
    /// Keeps a started session under `id`.
    pub(super) fn insert(&self, id: String, session: ClaudeSession) {
        self.by_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, session);
    }

    /// Stops every session at the same time and waits until all have stopped.
    pub(crate) async fn stop_all(&self) {
        let mut stopping: JoinSet<()> = self
            .take_all()
            .into_iter()
            .map(ClaudeSession::stop)
            .collect();
        while stopping.join_next().await.is_some() {}
    }

    /// Removes every session and returns them.
    fn take_all(&self) -> Vec<ClaudeSession> {
        self.by_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .map(|(_, session)| session)
            .collect()
    }
}
