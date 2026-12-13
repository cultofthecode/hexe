//! The Claude Code adapter: a Rust port of the Claude Agent SDK's transport and control protocol.
//! See ARCHITECTURE.md, "How the runner hosts Claude Code".

mod command;
mod events;

use std::fmt::Display;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hexe_shared::protocol::sessions::SessionEvent;
use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use events::{EventMapper, str_at};

/// How long each shutdown step waits for `claude` to exit, as in the Python SDK.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long the adapter keeps reading stdout after `claude` has exited, for lines still in the
/// pipe. A process that `claude` started can hold stdout open, so the adapter does not wait for
/// the end of stdout.
const STDOUT_DRAIN_LIMIT: Duration = Duration::from_secs(1);

/// The answer to every permission request until a client can answer them.
const PERMISSION_DENIED_MESSAGE: &str = "Hexe cannot answer permission requests yet.";

/// One running `claude` process in its own process group. Dropping it kills the whole group, so
/// a dropped session never leaves a process behind.
#[derive(Debug)]
pub(crate) struct ClaudeSession {
    process_group: ProcessGroup,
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
        self.process_group.signal(Signal::SIGTERM);
        if self.wait_for_exit().await {
            return;
        }
        self.process_group.signal(Signal::SIGKILL);
        if !self.wait_for_exit().await {
            self.io_task.abort();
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
        let process_group = ProcessGroup::led_by(&child)?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or_else(|| not_piped("stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| not_piped("stderr"))?;
        tokio::spawn(copy_to_runner_stderr(stderr));
        let (close_input, input_closed) = oneshot::channel();
        let connection = Connection::new(stdin, prompt, events, process_group.clone());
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
        self.process_group.signal(Signal::SIGKILL);
    }
}

/// The process group `claude` leads. Once `claude` has been reaped, its id can be given to an
/// unrelated process, so the group then gets one last SIGKILL and no signal after that.
#[derive(Debug, Clone)]
struct ProcessGroup {
    id: Pid,
    swept: Arc<AtomicBool>,
}

impl ProcessGroup {
    /// The group of `child`, which was started with `process_group(0)`, so the group id is its
    /// process id.
    fn led_by(child: &Child) -> io::Result<Self> {
        let id = child
            .id()
            .ok_or_else(|| io::Error::other("claude exited before it got a process group"))?;
        Ok(Self {
            id: Pid::from_raw(i32::try_from(id).map_err(io::Error::other)?),
            swept: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Sends `signal` to every process in the group, unless the group was swept.
    fn signal(&self, signal: Signal) {
        if self.swept.load(Ordering::SeqCst) {
            return;
        }
        match killpg(self.id, signal) {
            Ok(()) | Err(Errno::ESRCH) => {}
            Err(error) => eprintln!("cannot send {signal} to claude's process group: {error}"),
        }
    }

    /// Kills what is left of the group right after `claude` was reaped, then stops signalling it.
    fn sweep(&self) {
        self.signal(Signal::SIGKILL);
        self.swept.store(true, Ordering::SeqCst);
    }
}

/// The lines `claude` writes to stdout. A line that is not valid UTF-8 is decoded lossily, so
/// one bad byte does not stop the reading.
#[derive(Debug)]
struct StdoutLines {
    reader: Option<BufReader<ChildStdout>>,
    buffer: Vec<u8>,
}

impl StdoutLines {
    /// Reads from `stdout`.
    fn new(stdout: ChildStdout) -> Self {
        Self {
            reader: Some(BufReader::new(stdout)),
            buffer: Vec::new(),
        }
    }

    /// Whether more lines can come.
    fn is_open(&self) -> bool {
        self.reader.is_some()
    }

    /// The next line, or `None` once stdout has ended. A read error closes stdout, so
    /// `claude` gets an error when it writes instead of blocking on a full pipe.
    async fn next(&mut self) -> Option<String> {
        let reader = self.reader.as_mut()?;
        self.buffer.clear();
        match reader.read_until(b'\n', &mut self.buffer).await {
            Ok(0) => self.close(),
            Ok(_) => Some(String::from_utf8_lossy(&self.buffer).into_owned()),
            Err(error) => {
                log_io_error(error);
                self.close()
            }
        }
    }

    /// Stops reading and closes the pipe.
    fn close(&mut self) -> Option<String> {
        self.reader = None;
        None
    }
}

/// Copies what `claude` writes to stderr to the runner's stderr. `claude` runs in its own
/// process group, so writing to the terminal itself could stop it with SIGTTOU.
async fn copy_to_runner_stderr(mut stderr: ChildStderr) {
    tokio::io::copy(&mut stderr, &mut tokio::io::stderr())
        .await
        .map(drop)
        .unwrap_or_else(log_io_error);
}

/// The error for a standard stream that should be piped but is not.
fn not_piped(stream: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        format!("{stream} of claude is not piped"),
    )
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
    process_group: ProcessGroup,
}

impl Connection {
    /// Wraps the stdin of a started process. The prompt is sent once initialize succeeds.
    fn new(
        stdin: Option<ChildStdin>,
        prompt: String,
        events: mpsc::UnboundedSender<SessionEvent>,
        process_group: ProcessGroup,
    ) -> Self {
        Self {
            stdin,
            request_counter: 0,
            initialize_request_id: String::new(),
            prompt: Some(prompt),
            mapper: EventMapper::default(),
            events,
            process_group,
        }
    }

    /// Opens the control protocol and handles `claude`'s output until the process exits. Then
    /// sweeps the process group, handles the lines still in the pipe and sends `exited` last.
    async fn run(
        mut self,
        mut child: Child,
        stdout: ChildStdout,
        input_closed: oneshot::Receiver<()>,
    ) {
        self.initialize().await.unwrap_or_else(log_io_error);
        let mut lines = StdoutLines::new(stdout);
        let status = self
            .serve_until_exit(&mut child, &mut lines, input_closed)
            .await;
        self.process_group.sweep();
        self.drain(&mut lines).await;
        self.emit(events::exited(exit_code(status)));
    }

    /// Handles stdout lines and closes stdin when `input_closed` fires or its sender is
    /// dropped, until `claude` exits. Returns its exit status.
    async fn serve_until_exit(
        &mut self,
        child: &mut Child,
        lines: &mut StdoutLines,
        mut input_closed: oneshot::Receiver<()>,
    ) -> io::Result<ExitStatus> {
        loop {
            tokio::select! {
                biased;
                Some(line) = lines.next(), if lines.is_open() => self.handle_line(&line).await,
                _ = &mut input_closed, if self.stdin.is_some() => self.end_input(),
                status = child.wait() => return status,
            }
        }
    }

    /// Handles the lines left in the pipe after `claude` exited, for at most
    /// [`STDOUT_DRAIN_LIMIT`].
    async fn drain(&mut self, lines: &mut StdoutLines) {
        let drained = timeout(STDOUT_DRAIN_LIMIT, async {
            while let Some(line) = lines.next().await {
                self.handle_line(&line).await;
            }
        });
        if drained.await.is_err() {
            lines.close();
        }
    }

    /// Handles one line and logs a failed answer, which the session survives.
    async fn handle_line(&mut self, line: &str) {
        self.on_line(line).await.unwrap_or_else(log_io_error);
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

    /// Denies `can_use_tool` with a message, because no client can answer permission requests
    /// yet, and rejects every other subtype, which this adapter does not support.
    async fn on_control_request(&mut self, raw: &Value) -> io::Result<()> {
        let request_id = str_at(raw, "/request_id");
        let response = match str_at(raw, "/request/subtype") {
            "can_use_tool" => json!({
                "subtype": "success",
                "request_id": request_id,
                "response": { "behavior": "deny", "message": PERMISSION_DENIED_MESSAGE },
            }),
            subtype => json!({
                "subtype": "error",
                "request_id": request_id,
                "error": format!("Unsupported control request subtype: {subtype}"),
            }),
        };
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

/// A number for request ids, in place of the SDK's `os.urandom(4)`. It comes from the standard
/// library's hasher seed, not from a secure random source: request ids only need to differ.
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

    /// Writes a shell script that stands in for `claude` and makes it executable.
    fn script(folder: &Path, body: &str) -> PathBuf {
        let path = folder.join("claude.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        path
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
        assert!(matches!(
            kinds[2],
            SessionEventKind::PermissionRequest { .. }
        ));
        assert!(matches!(kinds[3], SessionEventKind::Message { .. }));
        assert!(matches!(kinds[4], SessionEventKind::Usage { .. }));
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
    async fn permission_requests_are_denied_until_a_client_can_answer() {
        let folder = project_folder("permission");
        let (sender, _events) = mpsc::unbounded_channel();
        let session =
            ClaudeSession::start_cli(&fake_claude(), &folder, "hi".to_string(), sender).unwrap();

        wait_until(|| folder.join("permission.json").exists()).await;
        session.stop().await;

        let answer: Value =
            serde_json::from_str(&std::fs::read_to_string(folder.join("permission.json")).unwrap())
                .unwrap();
        assert_eq!(answer["response"]["request_id"], "perm-1");
        assert_eq!(answer["response"]["response"]["behavior"], "deny");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn exited_arrives_while_a_child_keeps_stdout_open() {
        let folder = project_folder("stdout-held");
        let cli = script(&folder, "sleep 300 </dev/null &\necho $! > child\nexit 3");
        let (sender, mut events) = mpsc::unbounded_channel();

        let session = ClaudeSession::start_cli(&cli, &folder, "hi".to_string(), sender).unwrap();
        let mut last = next_kind(&mut events).await;
        while !matches!(last, SessionEventKind::Exited { .. }) {
            last = next_kind(&mut events).await;
        }

        assert_eq!(last, SessionEventKind::Exited { exit_code: Some(3) });
        let child: i32 = std::fs::read_to_string(folder.join("child"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        wait_until(|| !is_running(Pid::from_raw(child))).await;
        drop(session);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn invalid_utf8_line_does_not_stop_reading() {
        let folder = project_folder("utf8");
        let cli = script(
            &folder,
            r#"printf '\377\n'
echo '{"type":"system","subtype":"init","session_id":"s","model":"m"}'
cat >/dev/null"#,
        );
        let (sender, mut events) = mpsc::unbounded_channel();

        let session = ClaudeSession::start_cli(&cli, &folder, "hi".to_string(), sender).unwrap();
        let mut kind = next_kind(&mut events).await;
        while matches!(kind, SessionEventKind::Other) {
            kind = next_kind(&mut events).await;
        }
        session.stop().await;

        assert!(matches!(kind, SessionEventKind::Started { .. }));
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
