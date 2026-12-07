use futures_util::{SinkExt, StreamExt};
use hexe_shared::WEBSOCKET_PATH;
use hexe_shared::jsonrpc::{METHOD_NOT_FOUND, PARSE_ERROR, Response};
use hexe_shared::protocol::{PROTOCOL_VERSION, UNSUPPORTED_PROTOCOL_VERSION};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

async fn start_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(hexe_server::serve(listener));
    format!("ws://{address}{WEBSOCKET_PATH}")
}

async fn exchange(url: &str, request: &str) -> Response {
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    socket.send(Message::text(request)).await.unwrap();
    let reply = socket.next().await.unwrap().unwrap();
    serde_json::from_str(reply.to_text().unwrap()).unwrap()
}

fn initialize_request(protocol_version: u32) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": protocol_version, "clientName": "test"}
    })
    .to_string()
}

fn error_code(response: Response) -> i64 {
    response.into_result().unwrap_err().code
}

#[tokio::test]
async fn initialize_returns_server_protocol_version() {
    let url = start_server().await;

    let response = exchange(&url, &initialize_request(PROTOCOL_VERSION)).await;

    let result: Value = response.into_result().unwrap();
    assert_eq!(result["protocolVersion"], PROTOCOL_VERSION);
}

#[tokio::test]
async fn initialize_rejects_other_protocol_version() {
    let url = start_server().await;

    let response = exchange(&url, &initialize_request(PROTOCOL_VERSION + 1)).await;

    assert_eq!(error_code(response), UNSUPPORTED_PROTOCOL_VERSION);
}

#[tokio::test]
async fn unknown_method_returns_method_not_found() {
    let url = start_server().await;
    let request = json!({"jsonrpc": "2.0", "id": 2, "method": "nope"}).to_string();

    let response = exchange(&url, &request).await;

    assert_eq!(error_code(response), METHOD_NOT_FOUND);
}

#[tokio::test]
async fn invalid_json_returns_parse_error() {
    let url = start_server().await;

    let response = exchange(&url, "not json").await;

    assert_eq!(error_code(response), PARSE_ERROR);
}
