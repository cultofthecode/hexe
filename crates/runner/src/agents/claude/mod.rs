//! The Claude Code adapter: a Rust port of the Claude Agent SDK's transport and control protocol.
//! See ARCHITECTURE.md, "How the runner hosts Claude Code".

mod command;
mod events;

use std::fmt::Display;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use hexe_shared::protocol::sessions::SessionEvent;
use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout};

use events::{EventMapper, str_at};

/// How long each shutdown step waits for `claude` to exit, as in the Python SDK.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long the adapter keeps reading stdout after `claude` has exited, for lines still in the
/// pipe. A process that `claude` started can hold stdout open, so the adapter does not wait for
/// the end of stdout.
const STDOUT_DRAIN_LIMIT: Duration = Duration::from_secs(1);

/// How long a one-shot run waits for `claude` to report `idle` after a result before it ends
/// the input anyway, unless the user sets [`BACKGROUND_WAIT_CEILING_ENV`], as in the SDK.
const DEFAULT_BACKGROUND_WAIT_CEILING: Duration = Duration::from_secs(600);

/// The variable that overrides [`DEFAULT_BACKGROUND_WAIT_CEILING`], in milliseconds. `0` waits
/// without a limit.
const BACKGROUND_WAIT_CEILING_ENV: &str = "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS";

/// The longest stdout line the adapter accepts, as the SDK's default `max_buffer_size`. A
/// longer line is dropped, so output without newlines cannot fill the runner's memory.
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// How long a write to `claude`'s stdin may take. A `claude` that stops reading its stdin
/// must not block the I/O task, which also handles stopping the session.
const STDIN_WRITE_LIMIT: Duration = Duration::from_secs(5);

/// The answer to every permission request until a client can answer them.
const PERMISSION_DENIED_MESSAGE: &str = "Hexe cannot answer permission requests yet.";

/// One running `claude` process in its own process group. Dropping it kills the whole group, so
/// a dropped session never leaves a process behind.
///
/// Only the I/O task reaps `claude` and signals its group, so no signal can reach the group id
/// after `claude` was reaped and the id was given to another process. The session sends the
/// task [`Control`] commands instead.
#[derive(Debug)]
pub(crate) struct ClaudeSession {
    controls: mpsc::UnboundedSender<Control>,
    io_task: JoinHandle<()>,
}

/// What the session asks the I/O task to do.
#[derive(Debug, Clone, Copy)]
enum Control {
    /// Close `claude`'s stdin.
    CloseInput,
    /// Send a signal to `claude`'s process group.
    Signal(Signal),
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
    /// SIGTERM to the process group and waits, then sends SIGKILL and waits once more. The I/O
    /// task is never cancelled, so it always sends `exited`, even when this gives up waiting.
    pub(crate) async fn stop(mut self) {
        self.control(Control::CloseInput);
        if self.wait_for_exit().await {
            return;
        }
        self.control(Control::Signal(Signal::SIGTERM));
        if self.wait_for_exit().await {
            return;
        }
        self.control(Control::Signal(Signal::SIGKILL));
        self.wait_for_exit().await;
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
        let stdout = child.stdout.take().ok_or_else(|| not_piped("stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| not_piped("stderr"))?;
        tokio::spawn(copy_to_runner_stderr(stderr));
        let (controls, received) = mpsc::unbounded_channel();
        let connection = Connection::new(stdin, prompt, events, process_group);
        let io_task = tokio::spawn(connection.run(child, stdout, received));
        Ok(Self { controls, io_task })
    }

    /// Sends a command to the I/O task. When the task has ended, `claude` was reaped and its
    /// group swept, so there is nothing left to do.
    fn control(&self, control: Control) {
        let _ = self.controls.send(control);
    }

    /// Waits up to [`SHUTDOWN_GRACE`] for the process to exit and its I/O to end.
    async fn wait_for_exit(&mut self) -> bool {
        timeout(SHUTDOWN_GRACE, &mut self.io_task).await.is_ok()
    }
}

impl Drop for ClaudeSession {
    fn drop(&mut self) {
        self.control(Control::Signal(Signal::SIGKILL));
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
        Err(error) => log(format_args!(
            "cannot send {signal} to claude's process group: {error}"
        )),
    }
}

/// The lines `claude` writes to stdout. A line that is not valid UTF-8 is decoded lossily, so
/// one bad byte does not stop the reading. A line longer than [`MAX_LINE_BYTES`] is dropped.
#[derive(Debug)]
struct StdoutLines {
    reader: Option<BufReader<ChildStdout>>,
    buffer: Vec<u8>,
    dropping: bool,
}

impl StdoutLines {
    /// Reads from `stdout`.
    fn new(stdout: ChildStdout) -> Self {
        Self {
            reader: Some(BufReader::new(stdout)),
            buffer: Vec::new(),
            dropping: false,
        }
    }

    /// Whether more lines can come.
    fn is_open(&self) -> bool {
        self.reader.is_some()
    }

    /// The next line, or `None` once stdout has ended. A read error closes stdout, so
    /// `claude` gets an error when it writes instead of blocking on a full pipe.
    ///
    /// Cancel-safe: bytes of a line read before a cancellation stay in the buffer, and the next
    /// call goes on with the same line.
    async fn next(&mut self) -> Option<String> {
        loop {
            let reader = self.reader.as_mut()?;
            let room = (MAX_LINE_BYTES - self.buffer.len()) as u64;
            match reader.take(room).read_until(b'\n', &mut self.buffer).await {
                Ok(0) if self.buffer.is_empty() || self.dropping => return self.close(),
                Ok(0) => return Some(self.take_line()),
                Ok(_) if self.buffer.ends_with(b"\n") && self.dropping => self.end_dropping(),
                Ok(_) if self.buffer.ends_with(b"\n") => return Some(self.take_line()),
                Ok(_) if self.buffer.len() == MAX_LINE_BYTES => self.drop_long_line(),
                Ok(_) => {}
                Err(error) => {
                    log_io_error(error);
                    return self.close();
                }
            }
        }
    }

    /// Takes the line read so far out of the buffer.
    fn take_line(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.buffer)).into_owned()
    }

    /// Drops the part of a too long line read so far and drops the rest up to its end.
    fn drop_long_line(&mut self) {
        if !self.dropping {
            log(format_args!(
                "claude wrote a line longer than {MAX_LINE_BYTES} bytes; it is dropped"
            ));
        }
        self.dropping = true;
        self.buffer.clear();
    }

    /// The end of a too long line was reached; the next line is read normally.
    fn end_dropping(&mut self) {
        self.dropping = false;
        self.buffer.clear();
    }

    /// Stops reading and closes the pipe.
    fn close(&mut self) -> Option<String> {
        self.reader = None;
        None
    }
}

/// Copies what `claude` writes to stderr to the runner's stderr. `claude` runs in its own
/// process group, so writing to the terminal itself could stop it with SIGTTOU. When the
/// runner's stderr fails, for example because the terminal was closed, the rest is discarded,
/// so `claude` never gets an error for writing to stderr.
async fn copy_to_runner_stderr(mut stderr: ChildStderr) {
    if tokio::io::copy(&mut stderr, &mut tokio::io::stderr())
        .await
        .is_err()
    {
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    }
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
    process_group: Pid,
    result_received: bool,
    session_state: Option<String>,
    input_deadline: Option<Instant>,
}

impl Connection {
    /// Wraps the stdin of a started process. The prompt is sent once initialize succeeds.
    fn new(
        stdin: Option<ChildStdin>,
        prompt: String,
        events: mpsc::UnboundedSender<SessionEvent>,
        process_group: Pid,
    ) -> Self {
        Self {
            stdin,
            request_counter: 0,
            initialize_request_id: String::new(),
            prompt: Some(prompt),
            mapper: EventMapper::default(),
            events,
            process_group,
            result_received: false,
            session_state: None,
            input_deadline: None,
        }
    }

    /// Opens the control protocol and handles `claude`'s output until the process exits. Then
    /// sweeps the process group, handles the lines still in the pipe and sends `exited` last.
    async fn run(
        mut self,
        mut child: Child,
        stdout: ChildStdout,
        controls: mpsc::UnboundedReceiver<Control>,
    ) {
        self.initialize().await.unwrap_or_else(log_io_error);
        let mut lines = StdoutLines::new(stdout);
        let status = self
            .serve_until_exit(&mut child, &mut lines, controls)
            .await;
        signal_group(self.process_group, Signal::SIGKILL);
        self.drain(&mut lines).await;
        self.emit(events::exited(exit_code(status)));
    }

    /// Handles stdout lines, commands of the session and the end of a one-shot run until
    /// `claude` exits, and reaps it. Returns its exit status. Commands and the exit come first,
    /// so a flood of stdout cannot delay stopping the session.
    async fn serve_until_exit(
        &mut self,
        child: &mut Child,
        lines: &mut StdoutLines,
        mut controls: mpsc::UnboundedReceiver<Control>,
    ) -> io::Result<ExitStatus> {
        let mut controls_open = true;
        loop {
            let deadline = self.input_deadline;
            tokio::select! {
                biased;
                control = controls.recv(), if controls_open => match control {
                    Some(control) => self.apply(control),
                    None => controls_open = false,
                },
                status = child.wait() => return status,
                () = sleep_until(deadline.unwrap_or_else(Instant::now)),
                    if deadline.is_some() && self.stdin.is_some() => self.end_input(),
                Some(line) = lines.next(), if lines.is_open() => self.handle_line(&line).await,
            }
        }
    }

    /// Carries out a command of the session. `claude` has not been reaped yet, so the group id
    /// is still its own.
    fn apply(&mut self, control: Control) {
        match control {
            Control::CloseInput => self.end_input(),
            Control::Signal(signal) => signal_group(self.process_group, signal),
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

    /// Reacts to control messages and to the end of a turn the way the SDK's `Query` does.
    async fn answer(&mut self, raw: &Value) -> io::Result<()> {
        match (str_at(raw, "/type"), str_at(raw, "/subtype")) {
            ("control_response", _) => self.on_control_response(raw).await,
            ("control_request", _) => self.on_control_request(raw).await,
            ("result", _) => {
                self.on_result();
                Ok(())
            }
            ("system", "session_state_changed") => {
                self.on_session_state(str_at(raw, "/state"));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// A result ends the turn. Every session is a one-shot run until clients can send more
    /// prompts, so the input ends once `claude` is idle, or when it does not report its state.
    /// Otherwise the input ends at the latest after the background wait ceiling.
    fn on_result(&mut self) {
        self.result_received = true;
        if matches!(self.session_state.as_deref(), None | Some("idle")) {
            return self.end_input();
        }
        self.input_deadline = background_wait_ceiling().map(|ceiling| Instant::now() + ceiling);
    }

    /// The run ends when `claude` reports `idle` after a result.
    fn on_session_state(&mut self, state: &str) {
        self.session_state = Some(state.to_owned());
        if state == "idle" && self.result_received {
            self.end_input();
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

    /// Writes one JSON message as a line to `claude`'s stdin. A write that takes longer than
    /// [`STDIN_WRITE_LIMIT`] closes stdin, because `claude` has stopped reading it.
    async fn write(&mut self, message: &Value) -> io::Result<()> {
        let stdin = self.stdin.as_mut().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotConnected, "stdin of claude is closed")
        })?;
        let line = format!("{message}\n");
        let written = timeout(STDIN_WRITE_LIMIT, async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        })
        .await;
        written.unwrap_or_else(|_| {
            self.end_input();
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "claude stopped reading its stdin",
            ))
        })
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
        .inspect_err(|error| log(format_args!("corrupt line from claude: {error}")))
        .ok()
}

/// The exit code of `claude`, or `None` when a signal ended it or its status is unknown.
fn exit_code(status: io::Result<ExitStatus>) -> Option<i32> {
    status.inspect_err(|error| log_io_error(error)).ok()?.code()
}

/// How long a one-shot run waits for `idle` after a result, or `None` for no limit.
fn background_wait_ceiling() -> Option<Duration> {
    let Some(millis) = std::env::var(BACKGROUND_WAIT_CEILING_ENV)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    else {
        return Some(DEFAULT_BACKGROUND_WAIT_CEILING);
    };
    (millis > 0).then(|| Duration::from_millis(millis))
}

/// Logs an I/O error with `claude` that the session survives.
fn log_io_error(error: impl Display) {
    log(format_args!("claude session I/O failed: {error}"));
}

/// Writes a line to the runner's stderr. Unlike `eprintln!`, it does not panic when stderr is
/// gone, for example after the terminal was closed.
fn log(message: impl Display) {
    let _ = writeln!(io::stderr(), "{message}");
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
    async fn session_without_state_ends_its_input_after_the_result() {
        let folder = project_folder("one-shot");
        let (sender, mut events) = mpsc::unbounded_channel();

        let _session =
            ClaudeSession::start_cli(&fake_claude(), &folder, "hi".to_string(), sender).unwrap();
        let mut kind = next_kind(&mut events).await;
        while !matches!(kind, SessionEventKind::Exited { .. }) {
            kind = next_kind(&mut events).await;
        }

        assert_eq!(kind, SessionEventKind::Exited { exit_code: Some(0) });
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn session_ends_its_input_when_idle_follows_the_result() {
        let folder = project_folder("idle");
        let cli = script(
            &folder,
            r#"echo '{"type":"system","subtype":"session_state_changed","state":"running"}'
echo '{"type":"result","is_error":false}'
touch result-sent
sleep 1
echo '{"type":"system","subtype":"session_state_changed","state":"idle"}'
cat >/dev/null"#,
        );
        let (sender, mut events) = mpsc::unbounded_channel();

        let _session = ClaudeSession::start_cli(&cli, &folder, "hi".to_string(), sender).unwrap();
        let mut kind = next_kind(&mut events).await;
        while !matches!(kind, SessionEventKind::Exited { .. }) {
            kind = next_kind(&mut events).await;
        }

        assert_eq!(kind, SessionEventKind::Exited { exit_code: Some(0) });
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn line_split_by_a_cancelled_read_is_kept_whole() {
        let folder = project_folder("split");
        let cli = script(
            &folder,
            r#"printf '{"type":"system",'
touch half-written
sleep 1
echo '"subtype":"init","session_id":"s","model":"m"}'
cat >/dev/null"#,
        );
        let (sender, mut events) = mpsc::unbounded_channel();
        let session = ClaudeSession::start_cli(&cli, &folder, "hi".to_string(), sender).unwrap();
        wait_until(|| folder.join("half-written").exists()).await;

        session.control(Control::CloseInput);
        let kind = next_kind(&mut events).await;
        session.stop().await;

        assert!(matches!(kind, SessionEventKind::Started { .. }));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn too_long_line_is_dropped_and_reading_goes_on() {
        let folder = project_folder("long-line");
        let cli = script(
            &folder,
            r#"head -c 1100000 /dev/zero | tr '\0' 'x'
echo
echo '{"type":"system","subtype":"init","session_id":"s","model":"m"}'
cat >/dev/null"#,
        );
        let (sender, mut events) = mpsc::unbounded_channel();

        let session = ClaudeSession::start_cli(&cli, &folder, "hi".to_string(), sender).unwrap();
        let kind = next_kind(&mut events).await;
        session.stop().await;

        assert!(matches!(kind, SessionEventKind::Started { .. }));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[tokio::test]
    async fn signal_reaches_claude_while_stdout_floods() {
        let folder = project_folder("flood");
        let cli = script(&folder, r#"while :; do echo '{"type":"other"}'; done"#);
        let (sender, _events) = mpsc::unbounded_channel();
        let mut session =
            ClaudeSession::start_cli(&cli, &folder, "hi".to_string(), sender).unwrap();

        session.control(Control::Signal(Signal::SIGKILL));
        let ended = timeout(WAIT_LIMIT, &mut session.io_task).await;

        assert!(ended.is_ok());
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
