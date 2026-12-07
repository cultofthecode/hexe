mod local_server;

use std::error::Error;

use futures_util::{SinkExt, StreamExt};
use hexe_shared::jsonrpc::{Request, RequestId, Response};
use hexe_shared::protocol::{INITIALIZE, InitializeParams, InitializeResult, PROTOCOL_VERSION};
use hexe_shared::{APP_NAME, DEFAULT_SERVER_ADDRESS, WEBSOCKET_PATH};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let (url, _local_server) = match std::env::args().nth(1) {
        Some(url) => (url, None),
        None => (local_url(), local_server::ensure_running().await?),
    };
    let (mut socket, _) = tokio_tungstenite::connect_async(&url).await?;
    let result = initialize(&mut socket).await?;
    println!(
        "Connected to {} at {url} (protocol v{})",
        result.server_name, result.protocol_version
    );
    Ok(())
}

/// URL of the server on this machine.
fn local_url() -> String {
    format!("ws://{DEFAULT_SERVER_ADDRESS}{WEBSOCKET_PATH}")
}

/// Performs the protocol handshake with the server.
async fn initialize(socket: &mut Socket) -> Result<InitializeResult, Box<dyn Error>> {
    let params = InitializeParams {
        protocol_version: PROTOCOL_VERSION,
        client_name: format!("{APP_NAME} client"),
    };
    let request = Request::new(
        RequestId::Number(1),
        INITIALIZE,
        serde_json::to_value(params)?,
    );
    let response = call(socket, &request).await?;
    Ok(serde_json::from_value(response.into_result()?)?)
}

/// Sends a request and waits for the next text frame as its response.
async fn call(socket: &mut Socket, request: &Request) -> Result<Response, Box<dyn Error>> {
    socket
        .send(Message::text(serde_json::to_string(request)?))
        .await?;
    let reply = socket
        .next()
        .await
        .ok_or("server closed the connection")??;
    Ok(serde_json::from_str(reply.to_text()?)?)
}
