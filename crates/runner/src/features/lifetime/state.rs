//! How many clients are connected, and whether the runner keeps running when none is.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::timeout;

/// Decides when the runner is unused and may stop on its own. Clones share the same state.
#[derive(Debug, Clone)]
pub(crate) struct Lifetime {
    usage: Arc<watch::Sender<Usage>>,
}

/// The number of open client connections and the `keepRunning` setting that applies once none
/// is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Usage {
    connections: usize,
    keep_running: bool,
}

impl Usage {
    /// The rule: the runner is unused when no client is connected and `keepRunning` is off.
    fn is_unused(self) -> bool {
        self.connections == 0 && !self.keep_running
    }

    /// Counts one client less. When it was the last one, its `keepRunning` value, if it sent
    /// one, decides from now on: the last client to leave decides whether the runner stops.
    fn disconnect(&mut self, keep_running: Option<bool>) {
        self.connections -= 1;
        if self.connections > 0 {
            return;
        }
        if let Some(keep_running) = keep_running {
            self.keep_running = keep_running;
        }
    }
}

/// Counts one client connection until it is dropped, and holds the `keepRunning` value this
/// client sent last.
#[derive(Debug)]
pub(crate) struct Connected {
    lifetime: Lifetime,
    keep_running: Mutex<Option<bool>>,
}

impl Lifetime {
    /// No client connected yet, with `keepRunning` set to `keep_running`.
    pub(crate) fn new(keep_running: bool) -> Self {
        let usage = Usage {
            connections: 0,
            keep_running,
        };
        Self {
            usage: Arc::new(watch::Sender::new(usage)),
        }
    }

    /// Counts a new client connection until the returned value is dropped.
    pub(crate) fn connect(&self) -> Connected {
        self.usage.send_modify(|usage| usage.connections += 1);
        Connected {
            lifetime: self.clone(),
            keep_running: Mutex::new(None),
        }
    }

    /// Resolves once the runner has been unused for `grace` without a break. A client that
    /// connects within `grace` starts the wait over.
    pub(crate) async fn unused_for(&self, grace: Duration) {
        let mut usage = self.usage.subscribe();
        loop {
            usage
                .wait_for(|usage| usage.is_unused())
                .await
                .expect("invariant: self keeps the sender alive");
            if timeout(grace, usage.wait_for(|usage| !usage.is_unused()))
                .await
                .is_err()
            {
                return;
            }
        }
    }
}

impl Connected {
    /// Records whether this client wants the runner to keep running after it leaves. It applies
    /// if this client is the last one to disconnect.
    pub(super) fn set_keep_running(&self, keep_running: bool) {
        *self
            .keep_running
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(keep_running);
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        let keep_running = *self
            .keep_running
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        self.lifetime
            .usage
            .send_modify(|usage| usage.disconnect(keep_running));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRACE: Duration = Duration::from_millis(50);
    const LONGER_THAN_GRACE: Duration = Duration::from_millis(300);
    const WAIT_LIMIT: Duration = Duration::from_secs(10);

    fn usage(connections: usize, keep_running: bool) -> Usage {
        Usage {
            connections,
            keep_running,
        }
    }

    #[test]
    fn runner_is_unused_only_without_clients_and_with_keep_running_off() {
        let unused = [
            usage(0, false).is_unused(),
            usage(0, true).is_unused(),
            usage(1, false).is_unused(),
            usage(2, true).is_unused(),
        ];

        assert_eq!(unused, [true, false, false, false]);
    }

    #[test]
    fn the_last_client_to_disconnect_decides() {
        let mut last = usage(1, true);
        let mut not_last = usage(2, true);
        let mut silent = usage(1, true);

        last.disconnect(Some(false));
        not_last.disconnect(Some(false));
        silent.disconnect(None);

        assert_eq!(last, usage(0, false));
        assert_eq!(not_last, usage(1, true));
        assert_eq!(silent, usage(0, true));
    }

    #[tokio::test]
    async fn unused_for_resolves_when_no_client_connects() {
        let lifetime = Lifetime::new(false);

        let unused = timeout(WAIT_LIMIT, lifetime.unused_for(GRACE)).await;

        assert!(unused.is_ok());
    }

    #[tokio::test]
    async fn unused_for_waits_while_keep_running_is_on() {
        let lifetime = Lifetime::new(true);

        let unused = timeout(LONGER_THAN_GRACE, lifetime.unused_for(GRACE)).await;

        assert!(unused.is_err());
    }

    #[tokio::test]
    async fn unused_for_waits_while_a_client_is_connected() {
        let lifetime = Lifetime::new(false);
        let _connected = lifetime.connect();

        let unused = timeout(LONGER_THAN_GRACE, lifetime.unused_for(GRACE)).await;

        assert!(unused.is_err());
    }

    #[tokio::test]
    async fn unused_for_resolves_after_the_last_client_disconnects() {
        let lifetime = Lifetime::new(false);
        let first = lifetime.connect();
        let second = lifetime.connect();

        drop(first);
        drop(second);

        let unused = timeout(WAIT_LIMIT, lifetime.unused_for(GRACE)).await;
        assert!(unused.is_ok());
    }

    #[tokio::test]
    async fn a_last_client_with_keep_running_off_lets_the_runner_stop() {
        let lifetime = Lifetime::new(true);
        let keeping = lifetime.connect();
        let stopping = lifetime.connect();
        keeping.set_keep_running(true);
        stopping.set_keep_running(false);

        drop(keeping);
        drop(stopping);

        let unused = timeout(WAIT_LIMIT, lifetime.unused_for(GRACE)).await;
        assert!(unused.is_ok());
    }

    #[tokio::test]
    async fn a_last_client_with_keep_running_on_keeps_the_runner() {
        let lifetime = Lifetime::new(false);
        let keeping = lifetime.connect();
        let stopping = lifetime.connect();
        keeping.set_keep_running(true);
        stopping.set_keep_running(false);

        drop(stopping);
        drop(keeping);

        let unused = timeout(LONGER_THAN_GRACE, lifetime.unused_for(GRACE)).await;
        assert!(unused.is_err());
    }
}
