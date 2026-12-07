use hexe_shared::{DEFAULT_SERVER_ADDRESS, WEBSOCKET_PATH};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind(DEFAULT_SERVER_ADDRESS).await?;
    println!(
        "Listening on ws://{}{WEBSOCKET_PATH}",
        listener.local_addr()?
    );
    hexe_server::serve(listener).await
}
