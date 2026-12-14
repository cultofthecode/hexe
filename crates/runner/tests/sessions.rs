use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hexe_shared::jsonrpc::{INVALID_PARAMS, Notification, Response};
use hexe_shared::protocol::sessions::{
    PROJECT_FOLDER_NOT_FOUND, SESSION_EVENT, SessionEventKind, SessionEventParams,
    SessionStartResult,
};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::time::timeout;

const WAIT_LIMIT: Duration = Duration::from_secs(20);

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

/// A runner binary started for one test, with the fake agent as `claude` on its `PATH`.
struct RunnerProcess {
    process: Child,
    socket: PathBuf,
    base: PathBuf,
}

/// A short temporary directory no other test or test run uses. Short, because macOS limits
/// socket paths to 104 bytes.
fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hexe-s-{}-{}",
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

/// Starts the runner binary with `tests/fake_claude.sh` as `claude`.
async fn start_runner_process() -> RunnerProcess {
    start_runner_process_with("fake_claude.sh").await
}

/// Starts the runner binary on a socket in a fresh runtime directory, with the script `fake` in
/// `tests/` as `claude`, and waits until it listens.
async fn start_runner_process_with(fake: &str) -> RunnerProcess {
    let base = temp_dir();
    let bin = base.join("bin");
    std::fs::create_dir(&bin).unwrap();
    symlink(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join(fake),
        bin.join("claude"),
    )
    .unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut process = Command::new(env!("CARGO_BIN_EXE_hexe-runner"))
        .env("XDG_RUNTIME_DIR", &base)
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
    RunnerProcess {
        process,
        socket: base.join("hexe-runner.sock"),
        base,
    }
}

impl RunnerProcess {
    /// Stops the runner with SIGTERM, as a user would, and waits until it has exited.
    async fn stop(&mut self) -> std::process::ExitStatus {
        let pid = Pid::from_raw(i32::try_from(self.process.id().unwrap()).unwrap());
        kill(pid, Signal::SIGTERM).unwrap();
        timeout(WAIT_LIMIT, self.process.wait())
            .await
            .unwrap()
            .unwrap()
    }
}

/// Starts a runner inside the test process.
fn start_runner() -> PathBuf {
    let path = temp_dir().join("runner.sock");
    let listener = hexe_runner::bind(&path).unwrap();
    tokio::spawn(hexe_runner::serve(listener, true, std::future::pending()));
    path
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

/// Starts a session on the runner at `path` and reads what the runner sends on that connection:
/// the response, then the session's events until `exited`.
async fn start_session_and_read_events(
    path: &Path,
    project: &Path,
) -> (Response, Vec<SessionEventParams>) {
    let mut connection = BufReader::new(UnixStream::connect(path).await.unwrap());
    let line = format!("{}\n", session_start_request(project));
    connection
        .get_mut()
        .write_all(line.as_bytes())
        .await
        .unwrap();
    let response = serde_json::from_str(&next_line(&mut connection).await).unwrap();
    let mut events = Vec::new();
    while !matches!(events.last(), Some(SessionEventParams { event, .. }) if matches!(event.kind, SessionEventKind::Exited { .. }))
    {
        events.push(session_event(&next_line(&mut connection).await));
    }
    (response, events)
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
    assert_eq!(notification.method, SESSION_EVENT);
    serde_json::from_value(notification.params).unwrap()
}

/// The events of one run of the fake agent, in order. The first one is the answer to
/// `initialize`.
fn expected_fake_session() -> Vec<SessionEventKind> {
    vec![
        SessionEventKind::Other,
        SessionEventKind::Started {
            agent_session_id: "fake-session".to_owned(),
            model: "fake-model".to_owned(),
        },
        SessionEventKind::PermissionRequest {
            request_id: "perm-1".to_owned(),
            tool_name: "Bash".to_owned(),
            input: json!({"command": "ls"}),
        },
        SessionEventKind::Message {
            text: "hello".to_owned(),
            parent_tool_use_id: None,
        },
        SessionEventKind::Usage {
            input_tokens: 1,
            output_tokens: 2,
            cache_read_input_tokens: 0,
            cache_creation_input_tokens: 0,
            session_cost_usd: Some(0.01),
        },
        SessionEventKind::Done { is_error: false },
        SessionEventKind::Exited { exit_code: Some(0) },
    ]
}

fn session_start_request(project_path: &Path) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "sessions/start",
        "params": {"projectPath": project_path, "prompt": "Say hello"}
    })
}

async fn wait_until(condition: impl Fn() -> bool) {
    timeout(WAIT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

/// The process ids the fake agent wrote: its own and its background child's.
async fn agent_pids(project: &Path) -> Vec<Pid> {
    wait_until(|| project.join("pids").exists()).await;
    std::fs::read_to_string(project.join("pids"))
        .unwrap()
        .split_whitespace()
        .map(|pid| Pid::from_raw(pid.parse().unwrap()))
        .collect()
}

fn is_running(pid: Pid) -> bool {
    kill(pid, None) != Err(Errno::ESRCH)
}

#[tokio::test]
async fn session_start_starts_agent_in_project_folder_with_first_message() {
    let mut runner = start_runner_process().await;
    let project = runner.base.join("project");
    std::fs::create_dir(&project).unwrap();

    let response = exchange(&runner.socket, &session_start_request(&project)).await;

    let result: SessionStartResult =
        serde_json::from_value(response.into_result().unwrap()).unwrap();
    assert!(!result.session_id.is_empty());
    agent_pids(&project).await;
    let prompt: Value =
        serde_json::from_str(&std::fs::read_to_string(project.join("prompt.json")).unwrap())
            .unwrap();
    assert_eq!(prompt["message"]["content"], "Say hello");
    runner.stop().await;
    std::fs::remove_dir_all(&runner.base).unwrap();
}

#[tokio::test]
async fn session_events_reach_the_client_after_the_response_until_the_agent_exits() {
    let mut runner = start_runner_process().await;
    let project = runner.base.join("project");
    std::fs::create_dir(&project).unwrap();

    let (response, events) = start_session_and_read_events(&runner.socket, &project).await;

    let result: SessionStartResult =
        serde_json::from_value(response.into_result().unwrap()).unwrap();
    assert!(
        events
            .iter()
            .all(|params| params.session_id == result.session_id)
    );
    let kinds: Vec<_> = events.into_iter().map(|params| params.event.kind).collect();
    assert_eq!(kinds, expected_fake_session());
    runner.stop().await;
    std::fs::remove_dir_all(&runner.base).unwrap();
}

#[tokio::test]
async fn a_client_that_half_closes_and_falls_behind_gets_no_gaps_in_its_events() {
    let mut runner = start_runner_process_with("flood_claude.sh").await;
    let project = runner.base.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut connection = BufReader::new(UnixStream::connect(&runner.socket).await.unwrap());
    let line = format!("{}\n", session_start_request(&project));
    connection
        .get_mut()
        .write_all(line.as_bytes())
        .await
        .unwrap();
    connection.get_mut().shutdown().await.unwrap();
    wait_until(|| project.join("flooded").exists()).await;

    let numbers = message_numbers_until_closed_or_exited(&mut connection).await;

    let expected: Vec<usize> = (0..numbers.len()).collect();
    assert_eq!(numbers, expected, "the events have a gap");
    runner.stop().await;
    std::fs::remove_dir_all(&runner.base).unwrap();
}

/// Reads the response and then the numbers of the flood's messages ("m<number>") until the
/// runner closes the connection or the session's `exited` arrives.
async fn message_numbers_until_closed_or_exited(
    connection: &mut BufReader<UnixStream>,
) -> Vec<usize> {
    next_line(connection).await;
    let mut numbers = Vec::new();
    loop {
        let line = next_line(connection).await;
        if !line.ends_with('\n') {
            return numbers;
        }
        match session_event(&line).event.kind {
            SessionEventKind::Message { text, .. } => numbers.push(text[1..].parse().unwrap()),
            SessionEventKind::Exited { .. } => return numbers,
            _ => {}
        }
    }
}

#[tokio::test]
async fn stopping_runner_leaves_no_agent_process_behind() {
    let mut runner = start_runner_process().await;
    let project = runner.base.join("project");
    std::fs::create_dir(&project).unwrap();
    exchange(&runner.socket, &session_start_request(&project))
        .await
        .into_result()
        .unwrap();
    let pids = agent_pids(&project).await;

    let status = runner.stop().await;

    assert!(status.success());
    wait_until(|| !pids.iter().copied().any(is_running)).await;
    std::fs::remove_dir_all(&runner.base).unwrap();
}

#[tokio::test]
async fn session_start_rejects_missing_project_folder() {
    let path = start_runner();
    let missing = path.with_file_name("missing-project");

    let response = exchange(&path, &session_start_request(&missing)).await;

    let error = response.into_result().unwrap_err();
    assert_eq!(error.code, PROJECT_FOLDER_NOT_FOUND);
    assert!(error.message.contains("missing-project"));
}

#[tokio::test]
async fn session_start_rejects_relative_project_path() {
    let path = start_runner();

    let response = exchange(&path, &session_start_request(Path::new("project"))).await;

    assert_eq!(response.into_result().unwrap_err().code, INVALID_PARAMS);
}
