//! Hexe Runner transport: the local socket and the connection loop.
//!
//! Each message is one JSON-RPC 2.0 object on a single line, ended by `\n`.

mod rpc;
mod socket;

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::sleep;

pub use socket::{Listener, bind, default_path};

const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// Answers JSON-RPC requests on every connection the listener accepts. Never returns: when
/// accepting fails, for example because the process ran out of file descriptors, it logs the
/// error, waits a moment and tries again.
pub async fn serve(listener: Listener) {
    loop {
        match listener.socket.accept().await {
            Ok((connection, _)) => {
                tokio::spawn(handle_connection(connection));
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

/// Answers each request line until the client disconnects.
async fn handle_connection(connection: UnixStream) {
    let (reader, mut writer) = connection.into_split();
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let reply = rpc::handle_text(&line) + "\n";
        if writer.write_all(reply.as_bytes()).await.is_err() {
            break;
        }
    }
}
