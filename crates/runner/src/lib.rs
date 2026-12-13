//! Hexe Runner transport: the local socket and the connection loop.
//!
//! Each message is one JSON-RPC 2.0 object on a single line, ended by `\n`.

mod rpc;
mod socket;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

pub use socket::{bind, default_path};

/// Answers JSON-RPC requests on every connection the listener accepts until accepting fails.
///
/// # Errors
///
/// Returns the error that stopped the listener from accepting connections.
pub async fn serve(listener: UnixListener) -> std::io::Result<()> {
    loop {
        let (connection, _) = listener.accept().await?;
        tokio::spawn(handle_connection(connection));
    }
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
