//! One connection to the chosen server, over the same JSON-RPC protocol as the desktop client.

use std::fmt::Display;

use futures_util::{SinkExt, StreamExt};
use hexe_shared::APP_NAME;
use hexe_shared::jsonrpc::{Request, RequestId, Response};
use hexe_shared::protocol::{INITIALIZE, InitializeParams, InitializeResult, PROTOCOL_VERSION};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::output::{CliError, ErrorCode};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Connects to the server at `url`, runs the `initialize` handshake and closes the connection.
pub(crate) async fn handshake(url: &str) -> Result<InitializeResult, CliError> {
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|error| connection_failed(format!("cannot connect to {url}: {error}")))?;
    let result = initialize(&mut socket).await?;
    socket
        .close(None)
        .await
        .map_err(|error| connection_failed(format!("cannot close the connection: {error}")))?;
    Ok(result)
}

/// Performs the protocol handshake with the server.
async fn initialize(socket: &mut Socket) -> Result<InitializeResult, CliError> {
    let params = InitializeParams {
        protocol_version: PROTOCOL_VERSION,
        client_name: format!("{APP_NAME} CLI"),
    };
    let params = serde_json::to_value(params).expect("invariant: InitializeParams serializes");
    let request = Request::new(RequestId::Number(1), INITIALIZE, params);
    let result = call(socket, &request)
        .await?
        .into_result()
        .map_err(|error| CliError::new(ErrorCode::ServerError, error.to_string()))?;
    serde_json::from_value(result)
        .map_err(|error| connection_failed(format!("unexpected initialize result: {error}")))
}

/// Sends a request and waits for the next text frame as its response.
async fn call(socket: &mut Socket, request: &Request) -> Result<Response, CliError> {
    let text = serde_json::to_string(request).expect("invariant: requests always serialize");
    socket
        .send(Message::text(text))
        .await
        .map_err(connection_failed)?;
    let reply = socket
        .next()
        .await
        .ok_or_else(|| connection_failed("server closed the connection"))?
        .map_err(connection_failed)?;
    let reply = reply.to_text().map_err(connection_failed)?;
    serde_json::from_str(reply)
        .map_err(|error| connection_failed(format!("invalid response from server: {error}")))
}

fn connection_failed(message: impl Display) -> CliError {
    CliError::new(ErrorCode::ConnectionFailed, message.to_string())
}
