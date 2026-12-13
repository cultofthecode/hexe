mod local_runner;

use std::error::Error;

use hexe_shared::APP_NAME;
use hexe_shared::jsonrpc::{Request, RequestId, Response};
use hexe_shared::protocol::{INITIALIZE, InitializeParams, InitializeResult, PROTOCOL_VERSION};
use interprocess::local_socket::tokio::Stream;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let socket_path = local_runner::socket_path()?;
    let _local_runner = local_runner::ensure_running(&socket_path).await?;
    let mut connection = BufReader::new(local_runner::connect(&socket_path).await?);
    let result = initialize(&mut connection).await?;
    println!(
        "Connected to {} at {} (protocol v{})",
        result.server_name,
        socket_path.display(),
        result.protocol_version
    );
    Ok(())
}

/// Performs the protocol handshake with the runner.
async fn initialize(
    connection: &mut BufReader<Stream>,
) -> Result<InitializeResult, Box<dyn Error>> {
    let params = InitializeParams {
        protocol_version: PROTOCOL_VERSION,
        client_name: format!("{APP_NAME} client"),
    };
    let request = Request::new(
        RequestId::Number(1),
        INITIALIZE,
        serde_json::to_value(params)?,
    );
    let response = call(connection, &request).await?;
    Ok(serde_json::from_value(response.into_result()?)?)
}

/// Sends a request as one line and reads the next line as its response.
async fn call(
    connection: &mut BufReader<Stream>,
    request: &Request,
) -> Result<Response, Box<dyn Error>> {
    let line = serde_json::to_string(request)? + "\n";
    connection.get_mut().write_all(line.as_bytes()).await?;
    let mut reply = String::new();
    if connection.read_line(&mut reply).await? == 0 {
        return Err("runner closed the connection".into());
    }
    Ok(serde_json::from_str(&reply)?)
}
