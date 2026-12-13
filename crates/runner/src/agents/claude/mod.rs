//! The Claude Code adapter: a Rust port of the Claude Agent SDK's transport and control protocol.
//! See ARCHITECTURE.md, "How the runner hosts Claude Code".

mod command;
mod events;

use std::fmt::Display;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use hexe_shared::protocol::sessions::SessionEvent;
use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use events::{EventMapper, str_at};

/// How long each shutdown step waits for `claude` to exit, as in the Python SDK.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// One running `claude` process in its own process group. Dropping it kills the whole group, so
/// a dropped session never leaves a process behind.
#[derive(Debug)]
pub(crate) struct ClaudeSession {
    process_group: Pid,
    close_input: Option<oneshot::Sender<()>>,
    io_task: JoinHandle<()>,
}

impl ClaudeSession {
    /// Starts the installed `claude` in `project` and sends `prompt` as the first message once
    /// the control protocol is open. The session's events go to `events`; the last one is
    /// always `exited`.
    ///
    /// # Errors
    ///
    /// Fails when Claude Code is not installed or cannot be started.
    pub(crate) async fn start(
        project: &Path,
        prompt: String,
        events: mpsc::UnboundedSender<SessionEvent>,
    ) -> io::Result<Self> {
        let cli = tokio::task::spawn_blocking(command::find_cli)
            .await
            .map_err(io::Error::other)??;
        Self::start_cli(&cli, project, prompt, events)
    }

    /// Stops `claude` like the Python SDK's `close()`: closes stdin and waits, then sends
    /// SIGTERM to the process group and waits, then sends SIGKILL. Dropping the session at the
    /// end kills what is left of the group, such as servers `claude` started.
    pub(crate) async fn stop(mut self) {
        self.close_input.take();
        if self.wait_for_exit().await {
            return;
        }
        signal_group(self.process_group, Signal::SIGTERM);
        if self.wait_for_exit().await {
            return;
        }
        signal_group(self.process_group, Signal::SIGKILL);
        if let Err(error) = (&mut self.io_task).await {
            eprintln!("claude session task failed: {error}");
        }
    }

    /// Starts `cli` as `claude` and runs its I/O in a background task.
    fn start_cli(
        cli: &Path,
        project: &Path,
        prompt: String,
        events: mpsc::UnboundedSender<SessionEvent>,
    ) -> io::Result<Self> {
        let mut child = command::claude_command(cli, project).spawn()?;
        let process_group = process_group_of(&child)?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::BrokenPipe, "stdout of claude is not piped")
        })?;
        let (close_input, input_closed) = oneshot::channel();
        let connection = Connection::new(stdin, prompt, events);
        let io_task = tokio::spawn(connection.run(child, stdout, input_closed));
        Ok(Self {
            process_group,
            close_input: Some(close_input),
            io_task,
        })
    }

    /// Waits up to [`SHUTDOWN_GRACE`] for the process to exit and its I/O to end.
    async fn wait_for_exit(&mut self) -> bool {
        timeout(SHUTDOWN_GRACE, &mut self.io_task).await.is_ok()
    }
}

impl Drop for ClaudeSession {
    fn drop(&mut self) {
        signal_group(self.process_group, Signal::SIGKILL);
    }
}

/// The process group `claude` leads. It was started with `process_group(0)`, so the group id
/// is its process id.
fn process_group_of(child: &Child) -> io::Result<Pid> {
    let id = child
        .id()
        .ok_or_else(|| io::Error::other("claude exited before it got a process group"))?;
    Ok(Pid::from_raw(i32::try_from(id).map_err(io::Error::other)?))
}

/// Sends `signal` to every process in `group`. A group that no longer exists is fine.
fn signal_group(group: Pid, signal: Signal) {
    match killpg(group, signal) {
        Ok(()) | Err(Errno::ESRCH) => {}
        Err(error) => eprintln!("cannot send {signal} to claude's process group: {error}"),
    }
}

/// The SDK's control protocol state of one `claude` process, and where its events go.
#[derive(Debug)]
struct Connection {
    stdin: Option<ChildStdin>,
    request_counter: u64,
    initialize_request_id: String,
    prompt: Option<String>,
    mapper: EventMapper,
    events: mpsc::UnboundedSender<SessionEvent>,
}

impl Connection {
    /// Wraps the stdin of a started process. The prompt is sent once initialize succeeds.
    fn new(
        stdin: Option<ChildStdin>,
        prompt: String,
        events: mpsc::UnboundedSender<SessionEvent>,
    ) -> Self {
        Self {
            stdin,
            request_counter: 0,
            initialize_request_id: String::new(),
            prompt: Some(prompt),
            mapper: EventMapper::default(),
            events,
        }
    }

    /// Opens the control protocol, then handles each stdout line until `claude` closes stdout.
    /// Closes stdin when `input_closed` fires or its sender is dropped. Sends `exited` last,
    /// once the process has ended.
    async fn run(
        mut self,
        mut child: Child,
        stdout: ChildStdout,
        mut input_closed: oneshot::Receiver<()>,
    ) {
        self.initialize().await.unwrap_or_else(log_io_error);
        let mut lines = BufReader::new(stdout).lines();
        loop {
            tokio::select! {
                biased;
                line = lines.next_line() => if !self.on_read(line).await {
                    break;
                },
                _ = &mut input_closed, if self.stdin.is_some() => self.end_input(),
            }
        }
        self.emit(events::exited(exit_code(child.wait().await)));
    }

    /// Handles the result of one read from stdout. Returns whether stdout is still open.
    async fn on_read(&mut self, line: io::Result<Option<String>>) -> bool {
        match line {
            Ok(Some(line)) => {
                self.on_line(&line).await.unwrap_or_else(log_io_error);
                true
            }
            Ok(None) => false,
            Err(error) => {
                log_io_error(error);
                false
            }
        }
    }

    /// Answers one message where the control protocol needs it, then emits its events.
    async fn on_line(&mut self, line: &str) -> io::Result<()> {
        let Some(raw) = parse_line(line) else {
            return Ok(());
        };
        let answered = self.answer(&raw).await;
        self.mapper
            .map(raw)
            .into_iter()
            .for_each(|event| self.emit(event));
        answered
    }

    /// Reacts to control messages the way the SDK's `Query` does.
    async fn answer(&mut self, raw: &Value) -> io::Result<()> {
        match str_at(raw, "/type") {
            "control_response" => self.on_control_response(raw).await,
            "control_request" => self.on_control_request(raw).await,
            _ => Ok(()),
        }
    }

    /// Sends the prompt when `claude` accepts initialize, and ends the input when it refuses.
    async fn on_control_response(&mut self, raw: &Value) -> io::Result<()> {
        if str_at(raw, "/response/request_id") != self.initialize_request_id {
            return Ok(());
        }
        if str_at(raw, "/response/subtype") != "success" {
            self.end_input();
            return Ok(());
        }
        self.send_prompt().await
    }

    /// Leaves `can_use_tool` to whoever answers the `permission_request` event, and rejects
    /// every other subtype, which this adapter does not support.
    async fn on_control_request(&mut self, raw: &Value) -> io::Result<()> {
        let subtype = str_at(raw, "/request/subtype");
        if subtype == "can_use_tool" {
            return Ok(());
        }
        let response = json!({
            "subtype": "error",
            "request_id": str_at(raw, "/request_id"),
            "error": format!("Unsupported control request subtype: {subtype}"),
        });
        self.write(&json!({ "type": "control_response", "response": response }))
            .await
    }

    /// Sends the initialize control request that opens the control protocol.
    async fn initialize(&mut self) -> io::Result<()> {
        self.initialize_request_id = self
            .send_control_request(json!({ "subtype": "initialize", "hooks": null }))
            .await?;
        Ok(())
    }

    /// Sends the prompt as a user message with an empty session id, as the SDK does.
    async fn send_prompt(&mut self) -> io::Result<()> {
        let Some(prompt) = self.prompt.take() else {
            return Ok(());
        };
        self.write(&json!({
            "type": "user",
            "session_id": "",
            "message": { "role": "user", "content": prompt },
            "parent_tool_use_id": null,
        }))
        .await
    }

    /// Sends a control request with an SDK-style id, `req_<counter>_<8 hex digits>`, and
    /// returns the id.
    async fn send_control_request(&mut self, request: Value) -> io::Result<String> {
        self.request_counter += 1;
        let request_id = format!("req_{}_{:08x}", self.request_counter, random_u32());
        self.write(&json!({
            "type": "control_request",
            "request_id": request_id,
            "request": request,
        }))
        .await?;
        Ok(request_id)
    }

    /// Writes one JSON message as a line to `claude`'s stdin.
    async fn write(&mut self, message: &Value) -> io::Result<()> {
        let stdin = self.stdin.as_mut().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotConnected, "stdin of claude is closed")
        })?;
        stdin.write_all(format!("{message}\n").as_bytes()).await?;
        stdin.flush().await
    }

    /// Closes stdin, which tells `claude` that no more input comes.
    fn end_input(&mut self) {
        self.stdin = None;
    }

    /// Sends an event. When nobody listens anymore, the send fails and the event is dropped.
    fn emit(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }
}

/// Parses one stdout line. Blank and non-JSON lines carry no message.
fn parse_line(line: &str) -> Option<Value> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    serde_json::from_str(line)
        .inspect_err(|error| eprintln!("corrupt line from claude: {error}"))
        .ok()
}

/// The exit code of `claude`, or `None` when a signal ended it or its status is unknown.
fn exit_code(status: io::Result<ExitStatus>) -> Option<i32> {
    status.inspect_err(|error| log_io_error(error)).ok()?.code()
}

/// Logs an I/O error with `claude` that the session survives.
fn log_io_error(error: impl Display) {
    eprintln!("claude session I/O failed: {error}");
}

/// A random number for request ids, as the SDK's `os.urandom(4)`.
fn random_u32() -> u32 {
    RandomState::new().hash_one(()) as u32
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hexe_shared::protocol::sessions::SessionEventKind;
    use nix::sys::signal::kill;

    use super::*;

    const WAIT_LIMIT: Duration = Duration::from_secs(10);

    fn fake_claude() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.sh")
    }

    fn project_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("hexe-claude-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    async fn read_pids(folder: &Path) -> Vec<Pid> {
        wait_until(|| folder.join("pids").exists()).await;
        std::fs::read_to_string(folder.join("pids"))
            .unwrap()
            .split_whitespace()
            .map(|pid| Pid::from_raw(pid.parse().unwrap()))
            .collect()
    }

    fn is_running(pid: Pid) -> bool {
        kill(pid, None) != Err(Errno::ESRCH)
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

    async fn next_kind(events: &mut mpsc::UnboundedReceiver<SessionEvent>) -> SessionEventKind {
        timeout(WAIT_LIMIT, events.recv())
            .await
            .unwrap()
            .unwrap()
            .kind
    }

    #[tokio::test]
    async fn session_sends_prompt_after_initialize_and_emits_events() {
        let folder = project_folder("events");
        let (sender, mut events) = mpsc::unbounded_channel();

        let session =
            ClaudeSession::start_cli(&fake_claude(), &folder, "hi".to_string(), sender).unwrap();
        let mut kinds = Vec::new();
        while !matches!(kinds.last(), Some(SessionEventKind::Done { .. })) {
            kinds.push(next_kind(&mut events).await);
        }
        session.stop().await;

        assert!(matches!(kinds[0], SessionEventKind::Other));
        assert!(matches!(kinds[1], SessionEventKind::Started { .. }));
        assert!(matches!(kinds[2], SessionEventKind::Message { .. }));
        assert!(matches!(kinds[3], SessionEventKind::Usage { .. }));
        assert_eq!(
            next_kind(&mut events).await,
            SessionEventKind::Exited { exit_code: Some(0) }
        );
        let prompt: Value =
            serde_json::from_str(&std::fs::read_to_string(folder.join("prompt.json")).unwrap())
                .unwrap();
        assert_eq!(prompt["message"]["content"], "hi");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn dropping_session_kills_its_process_group() {
        let folder = project_folder("drop");
        let (sender, _events) = mpsc::unbounded_channel();
        let session =
            ClaudeSession::start_cli(&fake_claude(), &folder, "hi".to_string(), sender).unwrap();
        let pids = read_pids(&folder).await;

        drop(session);

        wait_until(|| !pids.iter().copied().any(is_running)).await;
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn stopping_session_leaves_no_process_behind() {
        let folder = project_folder("stop");
        let (sender, _events) = mpsc::unbounded_channel();
        let session =
            ClaudeSession::start_cli(&fake_claude(), &folder, "hi".to_string(), sender).unwrap();
        let pids = read_pids(&folder).await;

        session.stop().await;

        wait_until(|| !pids.iter().copied().any(is_running)).await;
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
