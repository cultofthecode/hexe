mod rpc;

use axum::Router;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::{Message, WebSocket};
use axum::response::Response;
use axum::routing::get;
use hexe_shared::WEBSOCKET_PATH;
use tokio::net::TcpListener;

/// Serves the Hexe Code protocol on the given listener until it shuts down.
pub async fn serve(listener: TcpListener) -> std::io::Result<()> {
    axum::serve(listener, router()).await
}

fn router() -> Router {
    Router::new().route(WEBSOCKET_PATH, get(upgrade))
}

async fn upgrade(upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(handle_socket)
}

/// Answers each JSON-RPC text frame until the client disconnects.
async fn handle_socket(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        let Message::Text(text) = message else {
            continue;
        };
        let reply = rpc::handle_text(&text);
        if socket.send(Message::Text(reply.into())).await.is_err() {
            break;
        }
    }
}
