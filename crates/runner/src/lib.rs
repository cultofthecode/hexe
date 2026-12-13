//! Hexe Runner transport: the local socket and the connection loop.
//!
//! Each message is one JSON-RPC 2.0 object on a single line, ended by `\n`.

mod rpc;
mod socket;

use interprocess::local_socket::tokio::{Listener, Stream};
use interprocess::local_socket::traits::tokio::Listener as _;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub use socket::{bind, default_path};

/// Answers JSON-RPC requests on every connection the listener accepts until accepting fails.
///
/// # Errors
///
/// Returns the error that stopped the listener from accepting connections.
pub async fn serve(listener: Listener) -> std::io::Result<()> {
    loop {
        let connection = listener.accept().await?;
        tokio::spawn(handle_connection(connection));
    }
}

/// Answers each request line until the client disconnects.
async fn handle_connection(connection: Stream) {
    let (reader, mut writer) = tokio::io::split(connection);
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let reply = rpc::handle_text(&line) + "\n";
        if writer.write_all(reply.as_bytes()).await.is_err() {
            break;
        }
    }
}
