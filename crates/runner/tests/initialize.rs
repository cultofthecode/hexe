use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hexe_shared::jsonrpc::{METHOD_NOT_FOUND, PARSE_ERROR, Response};
use hexe_shared::protocol::{PROTOCOL_VERSION, UNSUPPORTED_PROTOCOL_VERSION};
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::traits::tokio::Stream as _;
use interprocess::local_socket::{GenericFilePath, ToFsName};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

static NEXT_SOCKET: AtomicU32 = AtomicU32::new(0);

/// A socket name no other test or test run uses.
fn temp_socket_path() -> PathBuf {
    let name = format!(
        "hexe-runner-test-{}-{}",
        std::process::id(),
        NEXT_SOCKET.fetch_add(1, Ordering::Relaxed)
    );
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\{name}"))
    } else {
        std::env::temp_dir().join(format!("{name}.sock"))
    }
}

fn start_runner() -> PathBuf {
    let path = temp_socket_path();
    let listener = hexe_runner::bind(&path).unwrap();
    tokio::spawn(hexe_runner::serve(listener));
    path
}

async fn connect(path: &Path) -> std::io::Result<Stream> {
    Stream::connect(path.to_fs_name::<GenericFilePath>()?).await
}

async fn exchange(path: &Path, request: &str) -> Response {
    let mut connection = BufReader::new(connect(path).await.unwrap());
    let line = format!("{request}\n");
    connection
        .get_mut()
        .write_all(line.as_bytes())
        .await
        .unwrap();
    let mut reply = String::new();
    connection.read_line(&mut reply).await.unwrap();
    serde_json::from_str(&reply).unwrap()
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
async fn initialize_returns_runner_protocol_version() {
    let path = start_runner();

    let response = exchange(&path, &initialize_request(PROTOCOL_VERSION)).await;

    let result: Value = response.into_result().unwrap();
    assert_eq!(result["protocolVersion"], PROTOCOL_VERSION);
}

#[tokio::test]
async fn initialize_rejects_other_protocol_version() {
    let path = start_runner();

    let response = exchange(&path, &initialize_request(PROTOCOL_VERSION + 1)).await;

    assert_eq!(error_code(response), UNSUPPORTED_PROTOCOL_VERSION);
}

#[tokio::test]
async fn unknown_method_returns_method_not_found() {
    let path = start_runner();
    let request = json!({"jsonrpc": "2.0", "id": 2, "method": "nope"}).to_string();

    let response = exchange(&path, &request).await;

    assert_eq!(error_code(response), METHOD_NOT_FOUND);
}

#[tokio::test]
async fn invalid_json_returns_parse_error() {
    let path = start_runner();

    let response = exchange(&path, "not json").await;

    assert_eq!(error_code(response), PARSE_ERROR);
}

#[tokio::test]
async fn connection_answers_several_requests_in_order() {
    let path = start_runner();
    let mut connection = BufReader::new(connect(&path).await.unwrap());
    let requests = format!(
        "{}\n{}\n",
        initialize_request(PROTOCOL_VERSION),
        json!({"jsonrpc": "2.0", "id": 2, "method": "nope"})
    );

    connection
        .get_mut()
        .write_all(requests.as_bytes())
        .await
        .unwrap();
    let mut first = String::new();
    let mut second = String::new();
    connection.read_line(&mut first).await.unwrap();
    connection.read_line(&mut second).await.unwrap();

    assert!(
        serde_json::from_str::<Response>(&first)
            .unwrap()
            .into_result()
            .is_ok()
    );
    assert_eq!(
        error_code(serde_json::from_str(&second).unwrap()),
        METHOD_NOT_FOUND
    );
}

#[tokio::test]
async fn bind_refuses_socket_of_live_runner() {
    let path = start_runner();

    let second = hexe_runner::bind(&path);

    assert!(second.is_err());
    let response = exchange(&path, &initialize_request(PROTOCOL_VERSION)).await;
    assert!(response.into_result().is_ok());
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use super::*;

    #[tokio::test]
    async fn socket_file_is_private_to_its_owner() {
        let path = start_runner();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode();

        assert_eq!(mode & 0o777, 0o600);
    }

    #[tokio::test]
    async fn bind_replaces_socket_left_by_crashed_runner() {
        let path = temp_socket_path();
        drop(UnixListener::bind(&path).unwrap());

        let listener = hexe_runner::bind(&path).unwrap();
        tokio::spawn(hexe_runner::serve(listener));
        let response = exchange(&path, &initialize_request(PROTOCOL_VERSION)).await;

        assert!(response.into_result().is_ok());
    }

    #[tokio::test]
    async fn bind_refuses_to_remove_a_file_that_is_not_a_socket() {
        let path = temp_socket_path();
        std::fs::write(&path, "keep me").unwrap();

        let error = hexe_runner::bind(&path).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep me");
        std::fs::remove_file(&path).unwrap();
    }
}
