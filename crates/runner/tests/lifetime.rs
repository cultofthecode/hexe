use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hexe_runner::UNUSED_GRACE;
use hexe_shared::STOP_WHEN_UNUSED_FLAG;
use hexe_shared::jsonrpc::{INVALID_PARAMS, Notification, Response};
use hexe_shared::protocol::sessions::{SessionEventKind, SessionEventParams};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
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

/// Starts the runner binary with `STOP_WHEN_UNUSED_FLAG` in `base`, with `tests/quiet_claude.sh`
/// as `claude`, and waits until it listens.
async fn start_runner_process(base: &Path) -> Child {
    let bin = base.join("bin");
    std::fs::create_dir(&bin).unwrap();
    symlink(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("quiet_claude.sh"),
        bin.join("claude"),
    )
    .unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut process = Command::new(env!("CARGO_BIN_EXE_hexe-runner"))
        .arg(STOP_WHEN_UNUSED_FLAG)
        .env("XDG_RUNTIME_DIR", base)
        .env("PATH", path)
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

/// Starts a session in `project` on `connection` and reads what the runner sends until the
/// session has started.
async fn start_session_and_wait_until_started(
    connection: &mut BufReader<UnixStream>,
    project: &Path,
) {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "sessions/start",
        "params": {"projectPath": project, "prompt": "Run a long tool call"}
    });
    connection
        .get_mut()
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    next_line(connection).await;
    while !matches!(
        session_event(&next_line(connection).await).event.kind,
        SessionEventKind::Started { .. }
    ) {}
}

async fn next_line(connection: &mut BufReader<UnixStream>) -> String {
    let mut line = String::new();
    timeout(WAIT_LIMIT, connection.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    line
}

/// The params of a line that must be a `sessions/event` notification.
fn session_event(line: &str) -> SessionEventParams {
    let notification: Notification = serde_json::from_str(line).unwrap();
    serde_json::from_value(notification.params).unwrap()
}

/// The process id the quiet agent wrote.
fn agent_pid(project: &Path) -> Pid {
    let pid = std::fs::read_to_string(project.join("pid")).unwrap();
    Pid::from_raw(pid.trim().parse().unwrap())
}

fn is_running(pid: Pid) -> bool {
    kill(pid, None) != Err(Errno::ESRCH)
}

/// Stops the runner with SIGTERM, as a user would, and waits until it has exited.
async fn stop(process: &mut Child) {
    let pid = Pid::from_raw(i32::try_from(process.id().unwrap()).unwrap());
    kill(pid, Signal::SIGTERM).unwrap();
    timeout(WAIT_LIMIT, process.wait()).await.unwrap().unwrap();
}

/// Connects to the runner binary that runs in `base`.
async fn connect(base: &Path) -> BufReader<UnixStream> {
    BufReader::new(
        UnixStream::connect(base.join("hexe-runner.sock"))
            .await
            .unwrap(),
    )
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

#[tokio::test]
async fn runner_that_stops_when_unused_exits_after_the_client_leaves_during_a_quiet_session() {
    let base = temp_dir();
    let mut process = start_runner_process(&base).await;
    let project = base.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut connection = BufReader::new(
        UnixStream::connect(base.join("hexe-runner.sock"))
            .await
            .unwrap(),
    );
    start_session_and_wait_until_started(&mut connection, &project).await;
    let agent = agent_pid(&project);

    drop(connection);
    let status = timeout(WAIT_LIMIT, process.wait()).await.unwrap().unwrap();

    assert!(status.success());
    assert!(!is_running(agent));
    std::fs::remove_dir_all(&base).unwrap();
}

#[tokio::test]
async fn runner_that_stops_when_unused_keeps_counting_a_client_whose_line_cannot_be_read() {
    let base = temp_dir();
    let mut process = start_runner_process(&base).await;
    let project = base.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut connection = connect(&base).await;
    start_session_and_wait_until_started(&mut connection, &project).await;

    connection.get_mut().write_all(b"\xff\n").await.unwrap();
    sleep(UNUSED_GRACE + Duration::from_secs(1)).await;

    assert!(process.try_wait().unwrap().is_none());
    stop(&mut process).await;
    std::fs::remove_dir_all(&base).unwrap();
}

/// Pins a trade-off: the runner cannot tell a client that only closed its sending side from one
/// that has gone without writing to it, so it stops counting both.
#[tokio::test]
async fn runner_that_stops_when_unused_stops_counting_a_client_that_half_closes() {
    let base = temp_dir();
    let mut process = start_runner_process(&base).await;
    let project = base.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut connection = connect(&base).await;
    start_session_and_wait_until_started(&mut connection, &project).await;

    connection.get_mut().shutdown().await.unwrap();
    let status = timeout(WAIT_LIMIT, process.wait()).await.unwrap().unwrap();

    assert!(status.success());
    std::fs::remove_dir_all(&base).unwrap();
}

/// On Linux, a client that closes with lines it has not read makes the runner's next read fail
/// with `ConnectionReset` instead of reaching the end.
#[tokio::test]
async fn runner_that_stops_when_unused_exits_after_the_client_leaves_without_reading_its_last_line()
{
    let base = temp_dir();
    let mut process = start_runner_process(&base).await;
    let project = base.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut connection = connect(&base).await;
    start_session_and_wait_until_started(&mut connection, &project).await;
    let unknown = json!({"jsonrpc": "2.0", "id": 2, "method": "unknown/method"});
    connection
        .get_mut()
        .write_all(format!("{unknown}\n").as_bytes())
        .await
        .unwrap();
    connection.get_ref().readable().await.unwrap();

    drop(connection);
    let status = timeout(WAIT_LIMIT, process.wait()).await.unwrap().unwrap();

    assert!(status.success());
    std::fs::remove_dir_all(&base).unwrap();
}
