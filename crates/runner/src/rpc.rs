use hexe_shared::RUNNER_NAME;
use hexe_shared::jsonrpc::{
    ErrorObject, INVALID_PARAMS, METHOD_NOT_FOUND, Notification, PARSE_ERROR, Request, Response,
};
use hexe_shared::protocol::lifetime::LIFETIME_SET_KEEP_RUNNING;
use hexe_shared::protocol::sessions::SESSION_START;
use hexe_shared::protocol::{
    INITIALIZE, InitializeParams, InitializeResult, PROTOCOL_VERSION, UNSUPPORTED_PROTOCOL_VERSION,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use tokio::sync::{Notify, mpsc};

use crate::features::lifetime::{self, Lifetime};
use crate::features::sessions::{self, Sessions};

/// How many notifications of one request can wait for the client before the runner gives up on
/// the client and closes its connection.
pub(crate) const NOTIFICATION_BACKLOG: usize = 1024;

/// Sends notifications to the client of one connection. Clones send to the same client.
#[derive(Debug, Clone)]
pub(crate) struct Notifier {
    lines: mpsc::Sender<String>,
    overflow: Arc<Notify>,
    overflowed: Arc<AtomicBool>,
}

impl Notifier {
    /// A notifier and the channel its serialized notifications wait in until the connection
    /// writes them. When the channel is full, the notifier signals `overflow`, so the connection
    /// can close instead of keeping ever more lines for a client that does not read.
    pub(crate) fn new(overflow: Arc<Notify>) -> (Self, mpsc::Receiver<String>) {
        let (lines, notifications) = mpsc::channel(NOTIFICATION_BACKLOG);
        let notifier = Self {
            lines,
            overflow,
            overflowed: Arc::default(),
        };
        (notifier, notifications)
    }

    /// Sends the notification `method` with `params`. Does nothing once the client has gone, or
    /// once the backlog was full, so the client gets the notifications up to the first one that
    /// did not fit and none after it, never a stream with a gap.
    pub(crate) fn notify(&self, method: &str, params: Value) {
        if self.overflowed.load(Ordering::Relaxed) {
            return;
        }
        let notification = Notification::new(method, params);
        let line = serde_json::to_string(&notification)
            .expect("invariant: a notification of JSON values always serializes");
        if let Err(mpsc::error::TrySendError::Full(_)) = self.lines.try_send(line + "\n") {
            self.overflowed.store(true, Ordering::Relaxed);
            self.overflow.notify_one();
        }
    }
}

/// Turns one incoming JSON-RPC message into the serialized response. The handler of the request
/// sends its notifications through `notifier`.
pub async fn handle_text(
    text: &str,
    sessions: &Sessions,
    lifetime: &Lifetime,
    notifier: Notifier,
) -> String {
    let request = match serde_json::from_str::<Request>(text) {
        Ok(request) => request,
        Err(error) => return parse_error(&error),
    };
    let response = dispatch(request, sessions, lifetime, notifier).await;
    serde_json::to_string(&response).expect("JSON-RPC responses always serialize")
}

/// The serialized parse error response to a message that cannot be read as JSON, such as a line
/// that is not UTF-8.
pub(crate) fn parse_error(error: &impl std::fmt::Display) -> String {
    let response = Response::new(None, Err(ErrorObject::new(PARSE_ERROR, error.to_string())));
    serde_json::to_string(&response).expect("JSON-RPC responses always serialize")
}

async fn dispatch(
    request: Request,
    sessions: &Sessions,
    lifetime: &Lifetime,
    notifier: Notifier,
) -> Response {
    let result = match request.method.as_str() {
        INITIALIZE => initialize(request.params),
        SESSION_START => sessions::start(sessions, request.params, notifier).await,
        LIFETIME_SET_KEEP_RUNNING => lifetime::set_keep_running(lifetime, request.params),
        method => Err(ErrorObject::new(
            METHOD_NOT_FOUND,
            format!("unknown method: {method}"),
        )),
    };
    Response::new(Some(request.id), result)
}

fn initialize(params: Value) -> Result<Value, ErrorObject> {
    let params: InitializeParams = serde_json::from_value(params)
        .map_err(|error| ErrorObject::new(INVALID_PARAMS, error.to_string()))?;
    ensure_supported_version(params.protocol_version)?;
    let result = InitializeResult {
        protocol_version: PROTOCOL_VERSION,
        server_name: RUNNER_NAME.to_string(),
    };
    Ok(serde_json::to_value(result).expect("InitializeResult always serializes"))
}

fn ensure_supported_version(version: u32) -> Result<(), ErrorObject> {
    if version == PROTOCOL_VERSION {
        return Ok(());
    }
    Err(ErrorObject::new(
        UNSUPPORTED_PROTOCOL_VERSION,
        format!("unsupported protocol version {version}, runner speaks {PROTOCOL_VERSION}"),
    ))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn a_full_backlog_signals_an_overflow() {
        let overflow = Arc::new(Notify::new());
        let (notifier, _notifications) = Notifier::new(overflow.clone());

        for _ in 0..=NOTIFICATION_BACKLOG {
            notifier.notify("sessions/event", Value::Null);
        }

        timeout(Duration::from_secs(5), overflow.notified())
            .await
            .expect("no overflow was signalled");
    }

    #[tokio::test]
    async fn no_notification_is_taken_after_an_overflow_even_when_room_frees_up() {
        let (notifier, mut notifications) = Notifier::new(Arc::new(Notify::new()));
        for _ in 0..=NOTIFICATION_BACKLOG {
            notifier.notify("sessions/event", Value::Null);
        }

        notifications.recv().await.unwrap();
        notifier.notify("sessions/event", Value::from("late"));

        let mut taken = Vec::new();
        while let Ok(line) = notifications.try_recv() {
            taken.push(line);
        }
        assert_eq!(taken.len(), NOTIFICATION_BACKLOG - 1);
        assert!(taken.iter().all(|line| !line.contains("late")));
    }

    #[tokio::test]
    async fn notifications_within_the_backlog_signal_no_overflow() {
        let overflow = Arc::new(Notify::new());
        let (notifier, _notifications) = Notifier::new(overflow.clone());

        for _ in 0..NOTIFICATION_BACKLOG {
            notifier.notify("sessions/event", Value::Null);
        }

        assert!(timeout(Duration::ZERO, overflow.notified()).await.is_err());
    }
}
