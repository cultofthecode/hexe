use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hexe_runner::UNUSED_GRACE;
use hexe_shared::STOP_WHEN_UNUSED_FLAG;
use hexe_shared::jsonrpc::{INVALID_PARAMS, Response};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

const WAIT_LIMIT: Duration = Duration::from_secs(20);

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

/// A short private temporary directory no other test or test run uses. Short, because macOS
/// limits socket paths to 104 bytes.
fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hexe-l-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)
        .unwrap();
    dir
}

/// Starts a runner inside the test process.
fn start_runner() -> PathBuf {
    let path = temp_dir().join("runner.sock");
    let listener = hexe_runner::bind(&path).unwrap();
    tokio::spawn(hexe_runner::serve(listener, true, std::future::pending()));
    path
}

/// Starts the runner binary with `STOP_WHEN_UNUSED_FLAG` in `base` and waits until it listens.
async fn start_runner_process(base: &Path) -> Child {
    let mut process = Command::new(env!("CARGO_BIN_EXE_hexe-runner"))
        .arg(STOP_WHEN_UNUSED_FLAG)
        .env("XDG_RUNTIME_DIR", base)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(process.stdout.take().unwrap());
    let mut listening = String::new();
    timeout(WAIT_LIMIT, stdout.read_line(&mut listening))
        .await
        .unwrap()
        .unwrap();
    process
}

async fn exchange(path: &Path, request: &Value) -> Response {
    let mut connection = BufReader::new(UnixStream::connect(path).await.unwrap());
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

fn set_keep_running_request(params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "lifetime/setKeepRunning", "params": params})
}

#[tokio::test]
async fn set_keep_running_returns_an_empty_result() {
    let path = start_runner();

    let response = exchange(
        &path,
        &set_keep_running_request(json!({"keepRunning": false})),
    )
    .await;

    assert_eq!(response.into_result().unwrap(), json!({}));
}

#[tokio::test]
async fn set_keep_running_rejects_params_without_keep_running() {
    let path = start_runner();

    let response = exchange(&path, &set_keep_running_request(json!({}))).await;

    assert_eq!(response.into_result().unwrap_err().code, INVALID_PARAMS);
}

#[tokio::test]
async fn runner_that_stops_when_unused_runs_while_a_client_is_connected_and_exits_after() {
    let base = temp_dir();
    let mut process = start_runner_process(&base).await;
    let connection = UnixStream::connect(base.join("hexe-runner.sock"))
        .await
        .unwrap();

    sleep(UNUSED_GRACE + Duration::from_secs(1)).await;
    let ran_while_connected = process.try_wait().unwrap().is_none();
    drop(connection);
    let status = timeout(WAIT_LIMIT, process.wait()).await.unwrap().unwrap();

    assert!(ran_while_connected);
    assert!(status.success());
    std::fs::remove_dir_all(&base).unwrap();
}
