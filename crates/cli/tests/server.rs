use std::path::PathBuf;
use std::process::Output;

use hexe_shared::WEBSOCKET_PATH;
use hexe_shared::protocol::PROTOCOL_VERSION;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::process::Command;

async fn start_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(hexe_server::serve(listener));
    format!("ws://{address}{WEBSOCKET_PATH}")
}

/// URL of a port that nothing listens on.
async fn closed_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    format!("ws://{address}{WEBSOCKET_PATH}")
}

fn config_dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hexe-cli-e2e-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

async fn hexe(config_dir: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hexe"))
        .args(args)
        .env("HEXE_CONFIG_DIR", config_dir)
        .output()
        .await
        .unwrap()
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn stderr_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stderr).unwrap()
}

#[tokio::test]
async fn add_use_and_list_a_running_server() {
    let url = start_server().await;
    let dir = config_dir("add-use-list");

    let added = hexe(&dir, &["--json", "server", "add", "dev", &url]).await;
    let used = hexe(&dir, &["server", "use", "dev"]).await;
    let listed = hexe(&dir, &["server", "list", "--json"]).await;

    assert_eq!(added.status.code(), Some(0));
    assert_eq!(
        stdout_json(&added),
        json!({"name": "dev", "url": url, "serverName": "Hexe Code server", "protocolVersion": PROTOCOL_VERSION})
    );
    assert_eq!(used.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&used.stdout),
        "Default server: dev\n"
    );
    assert_eq!(
        stdout_json(&listed),
        json!({"servers": [
            {"name": "local", "url": "ws://127.0.0.1:7420/ws", "default": false},
            {"name": "dev", "url": url, "default": true}
        ]})
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn add_unreachable_server_fails_with_connection_failed() {
    let url = closed_url().await;
    let dir = config_dir("add-unreachable");

    let output = hexe(&dir, &["server", "add", "down", &url, "--json"]).await;

    assert_eq!(output.status.code(), Some(4));
    assert_eq!(stderr_json(&output)["error"]["code"], "connection_failed");
    assert!(!dir.exists());
}

#[tokio::test]
async fn unknown_server_flag_fails_with_server_not_found() {
    let dir = config_dir("unknown-flag");

    let output = hexe(&dir, &["--server", "nope", "--json", "server", "list"]).await;

    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        stderr_json(&output),
        json!({"error": {"code": "server_not_found", "message": "no saved server named 'nope'"}})
    );
}

#[tokio::test]
async fn bad_arguments_fail_with_usage() {
    let dir = config_dir("bad-arguments");

    let json = hexe(&dir, &["--json", "server", "use"]).await;
    let text = hexe(&dir, &["server", "nope"]).await;

    assert_eq!(json.status.code(), Some(2));
    assert_eq!(stderr_json(&json)["error"]["code"], "usage");
    assert_eq!(text.status.code(), Some(2));
}
