//! Hexe Runner transport: the local socket and the connection loop.
//!
//! Each message is one JSON-RPC 2.0 object on a single line, ended by `\n`.

mod agents;
mod features;
mod rpc;
mod socket;

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::Notify;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::time::sleep;

use features::lifetime::{Connected, Lifetime};
use features::sessions::Sessions;
use rpc::Notifier;
pub use socket::{Listener, bind, default_path};

const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// How many lines wait for a connection's writer. A response waits for room; the notifications
/// wait in their own backlog (see [`rpc::NOTIFICATION_BACKLOG`]).
const OUTGOING_CAPACITY: usize = 64;

/// How long a runner with `keepRunning` off waits without a client before it stops. Long enough
/// for a client to connect after it started the runner, or to reconnect.
pub const UNUSED_GRACE: Duration = Duration::from_secs(5);

/// Answers JSON-RPC requests on every connection the listener accepts until `shutdown`
/// completes, or until `keepRunning` is off and no client has been connected for
/// [`UNUSED_GRACE`]. `keep_running` is the initial `keepRunning` setting; clients change it with
/// [`LIFETIME_SET_KEEP_RUNNING`](hexe_shared::protocol::lifetime::LIFETIME_SET_KEEP_RUNNING).
/// Then it closes the socket and releases the runner lock, so a new runner can start at once,
/// stops every agent session and returns. When accepting fails, for example because the process
/// ran out of file descriptors, it logs the error, waits a moment and tries again.
pub async fn serve(listener: Listener, keep_running: bool, shutdown: impl Future<Output = ()>) {
    let sessions = Sessions::default();
    let lifetime = Lifetime::new(keep_running);
    tokio::select! {
        () = accept_connections(&listener, &sessions, &lifetime) => {}
        () = lifetime.unused_for(UNUSED_GRACE) => {}
        () = shutdown => {}
    }
    drop(listener);
    sessions.stop_all().await;
}

/// Accepts connections forever and answers each one in its own task. Each connection counts as
/// a client of `lifetime` until it closes.
async fn accept_connections(listener: &Listener, sessions: &Sessions, lifetime: &Lifetime) {
    loop {
        match listener.socket.accept().await {
            Ok((connection, _)) => {
                let connected = lifetime.connect();
                tokio::spawn(handle_connection(connection, sessions.clone(), connected));
            }
            Err(error) => wait_after_accept_error(&error).await,
        }
    }
}

/// Logs a failed `accept` and waits before the next one, so a lasting error does not spin.
async fn wait_after_accept_error(error: &std::io::Error) {
    eprintln!("cannot accept a connection: {error}");
    sleep(ACCEPT_RETRY_DELAY).await;
}

/// Answers each request line until the client stops sending, then keeps writing until the
/// notifications end or a write fails. Writing runs in its own task, so responses and
/// notifications share one ordered stream of lines. A client that falls more than
/// [`rpc::NOTIFICATION_BACKLOG`] notifications behind is disconnected at any time, also after it
/// stopped sending, so it cannot make the runner keep ever more lines in memory, and it never
/// gets a stream with gaps.
/// `connected` counts the client until the connection closes.
async fn handle_connection(connection: UnixStream, sessions: Sessions, connected: Connected) {
    let (reader, writer) = connection.into_split();
    let (outgoing, to_write) = mpsc::channel(OUTGOING_CAPACITY);
    let mut writing = tokio::spawn(write_lines(writer, to_write));
    let overflow = Arc::new(Notify::new());
    let requests_then_writes = async {
        answer_requests(reader, &sessions, connected.lifetime(), outgoing, &overflow).await;
        (&mut writing).await.ok();
    };
    tokio::select! {
        () = requests_then_writes => {}
        () = overflow.notified() => {
            eprintln!("closing a connection whose client does not read its notifications");
            writing.abort();
        }
    }
}

/// Answers each request line until the client stops sending or the connection can no longer be
/// written to. Then it drops `outgoing`, so the writer ends once the last notification is written.
async fn answer_requests(
    reader: OwnedReadHalf,
    sessions: &Sessions,
    lifetime: &Lifetime,
    outgoing: Sender<String>,
    overflow: &Arc<Notify>,
) {
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if !answer(&line, sessions, lifetime, &outgoing, overflow).await {
            break;
        }
    }
}

/// Answers one request line. The notifications the request causes, such as the events of a
/// session it starts, are written only after its response. Returns false when the connection
/// can no longer be written to.
async fn answer(
    line: &str,
    sessions: &Sessions,
    lifetime: &Lifetime,
    outgoing: &Sender<String>,
    overflow: &Arc<Notify>,
) -> bool {
    let (notifier, notifications) = Notifier::new(overflow.clone());
    let reply = rpc::handle_text(line, sessions, lifetime, notifier).await + "\n";
    if outgoing.send(reply).await.is_err() {
        return false;
    }
    tokio::spawn(pass_on(notifications, outgoing.clone()));
    true
}

/// Passes each line on to the connection's writer until no more lines come or the writer has
/// stopped.
async fn pass_on(mut lines: Receiver<String>, outgoing: Sender<String>) {
    while let Some(line) = lines.recv().await {
        if outgoing.send(line).await.is_err() {
            break;
        }
    }
}

/// Writes each line to the client until a write fails or no more lines come.
async fn write_lines(mut writer: OwnedWriteHalf, mut lines: Receiver<String>) {
    while let Some(line) = lines.recv().await {
        if writer.write_all(line.as_bytes()).await.is_err() {
            break;
        }
    }
}
