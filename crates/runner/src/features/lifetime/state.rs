//! How many clients are connected, and whether the runner keeps running when none is.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::timeout;

/// Decides when the runner is unused and may stop on its own. Clones share the same state.
#[derive(Debug, Clone)]
pub(crate) struct Lifetime {
    usage: Arc<watch::Sender<Usage>>,
}

/// The number of open client connections and the `keepRunning` setting.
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
}

/// Counts one client connection until it is dropped.
#[derive(Debug)]
pub(crate) struct Connected {
    lifetime: Lifetime,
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
        }
    }

    /// Records whether the runner keeps running when no client is connected. The last value any
    /// client sent holds; a client that sends none, such as a probe, changes nothing.
    pub(super) fn set_keep_running(&self, keep_running: bool) {
        self.usage
            .send_modify(|usage| usage.keep_running = keep_running);
    }

    /// Resolves once the runner has been unused for `grace` without a break. A client that
    /// connects, or `keepRunning` turned on, within `grace` starts the wait over.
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
    /// The state this connection counts in.
    pub(crate) fn lifetime(&self) -> &Lifetime {
        &self.lifetime
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.lifetime
            .usage
            .send_modify(|usage| usage.connections -= 1);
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
    async fn the_last_value_sent_holds_when_the_clients_leave() {
        let lifetime = Lifetime::new(true);
        let first = lifetime.connect();
        let second = lifetime.connect();
        lifetime.set_keep_running(false);
        drop(first);

        drop(second);

        let unused = timeout(WAIT_LIMIT, lifetime.unused_for(GRACE)).await;
        assert!(unused.is_ok());
    }

    #[tokio::test]
    async fn a_client_that_sends_nothing_does_not_change_the_value() {
        let lifetime = Lifetime::new(true);
        let deciding = lifetime.connect();
        let probe = lifetime.connect();
        lifetime.set_keep_running(false);
        drop(deciding);

        drop(probe);

        let unused = timeout(WAIT_LIMIT, lifetime.unused_for(GRACE)).await;
        assert!(unused.is_ok());
    }

    #[tokio::test]
    async fn turning_keep_running_on_keeps_an_unused_runner() {
        let lifetime = Lifetime::new(false);

        lifetime.set_keep_running(true);

        let unused = timeout(LONGER_THAN_GRACE, lifetime.unused_for(GRACE)).await;
        assert!(unused.is_err());
    }
}
