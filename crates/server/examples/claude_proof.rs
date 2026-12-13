//! Throwaway proof for HEX-8: the runner starts the unmodified `claude`
//! binary the same way the Claude Agent SDK does, and maps its output to the
//! shared session events. HEX-9 replaces it with the adapter in `agents/`.
//!
//! It mirrors `SubprocessCLITransport` and `Query` of the Python SDK 0.2.193
//! and `ProcessTransport` of the TypeScript SDK 0.3.346: the same binary
//! lookup, flags, environment, initialize handshake, control protocol, end of
//! input and shutdown.
//!
//! Run it with `cargo run -p hexe-server --example claude_proof -- <dir> <prompt>`.
//! It allows every permission request, so point it at a scratch directory.

use std::{
    hash::{BuildHasher, RandomState},
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    time::timeout,
};

/// The flags both SDKs always pass, plus the one they add for a permission callback.
const CLI_ARGS: [&str; 6] = [
    "--output-format",
    "stream-json",
    "--verbose",
    "--input-format",
    "stream-json",
    "--permission-prompt-tool=stdio",
];

/// The entrypoint Claude Code reports for Hexe sessions, as T3 Code reports `t3-code`.
const ENTRYPOINT: &str = "hexe";

/// Variables a parent Claude session sets. They must not leak into the child,
/// for example when Hexe itself is started from Claude Code. T3 Code's list,
/// plus `CLAUDE_CODE_SSE_PORT` as other ports remove it, plus the variables
/// Claude Code 2.1.346 sets for its own child processes.
const HOST_SESSION_VARIABLES: [&str; 17] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE",
    "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
    "AI_AGENT",
];

/// How the app names itself to Claude Code, as the SDK's `client_app` option does.
const CLIENT_APP: &str = concat!("hexe/", env!("CARGO_PKG_VERSION"));

/// How long each shutdown step waits for `claude` to exit, as in the Python SDK.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// The proposed set of session events that every agent adapter emits.
#[derive(Debug)]
#[expect(dead_code, reason = "the proof only prints the events")]
enum SessionEvent {
    Started {
        session_id: String,
        model: String,
    },
    Message {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        is_error: bool,
    },
    PermissionRequest {
        request_id: String,
        tool_name: String,
        input: Value,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        cache_read_input_tokens: u64,
        cache_creation_input_tokens: u64,
        session_cost_usd: Option<f64>,
    },
    Done {
        is_error: bool,
    },
    Other {
        raw_type: String,
    },
}

/// One running `claude` process and the SDK control protocol state around it.
#[derive(Debug)]
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    request_counter: u64,
    initialize_request_id: String,
    prompt: Option<String>,
    session_state: Option<String>,
    result_received: bool,
}

/// Starts `claude`, sends one prompt, prints the session events and stops it.
#[tokio::main]
async fn main() -> io::Result<()> {
    let (dir, prompt) = parse_args()?;
    let cli = tokio::task::spawn_blocking(find_cli).await??;
    let mut child = spawn_claude(&cli, &dir)?;
    let stdout = child.stdout.take().expect("invariant: stdout is piped");
    let mut session = Session::new(child, prompt);
    let mut lines = BufReader::new(stdout).lines();

    session.initialize().await?;
    while let Some(line) = lines.next_line().await? {
        let Some(raw) = parse_line(&line) else {
            continue;
        };
        to_session_events(&raw)
            .iter()
            .for_each(|event| println!("{event:?}"));
        session.on_message(&raw).await?;
    }
    session.close().await
}

/// Reads the working directory and the prompt from the command line.
fn parse_args() -> io::Result<(String, String)> {
    let mut args = std::env::args().skip(1);
    match (args.next(), args.next()) {
        (Some(dir), Some(prompt)) => Ok((dir, prompt)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: claude_proof <dir> <prompt>",
        )),
    }
}

/// Finds the installed `claude` binary like the Python SDK: first on `PATH`,
/// then in the usual install locations.
fn find_cli() -> io::Result<PathBuf> {
    find_on_path()
        .or_else(find_in_install_locations)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Claude Code not found. Install it with: npm install -g @anthropic-ai/claude-code",
            )
        })
}

/// The binary name of Claude Code on this platform.
fn cli_name() -> &'static str {
    if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    }
}

/// The first `claude` binary in an absolute `PATH` entry.
fn find_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(cli_name()))
        .find(|candidate| candidate.is_file())
}

/// The first `claude` binary in the install locations the Python SDK checks.
fn find_in_install_locations() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os(if cfg!(windows) {
        "USERPROFILE"
    } else {
        "HOME"
    })?);
    install_locations(&home)
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// The install locations the Python SDK checks on macOS and Linux.
#[cfg(not(windows))]
fn install_locations(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".npm-global/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
        home.join(".local/bin/claude"),
        home.join("node_modules/.bin/claude"),
        home.join(".yarn/bin/claude"),
        home.join(".claude/local/claude"),
    ]
}

/// The install location the Python SDK checks on Windows.
#[cfg(windows)]
fn install_locations(home: &Path) -> Vec<PathBuf> {
    vec![home.join(".local/bin/claude.exe")]
}

/// Starts `claude` with the SDK flags and the user's own environment and
/// sign-in, without the variables of a parent Claude session and with Hexe
/// as the entrypoint, as T3 Code does.
fn spawn_claude(cli: &Path, dir: &str) -> io::Result<Child> {
    let mut command = Command::new(cli);
    HOST_SESSION_VARIABLES.iter().for_each(|key| {
        command.env_remove(key);
    });
    command
        .args(CLI_ARGS)
        .current_dir(dir)
        .env("CLAUDE_CODE_ENTRYPOINT", ENTRYPOINT)
        .env("PWD", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    set_env_unless_present(&mut command, "CLAUDE_CODE_SDK_READS_SESSION_STATE", "1");
    set_env_unless_present(&mut command, "CLAUDE_AGENT_SDK_CLIENT_APP", CLIENT_APP);
    command.spawn()
}

/// Sets an environment variable for the child only if the user has not set it.
fn set_env_unless_present(command: &mut Command, key: &str, value: &str) {
    if std::env::var_os(key).is_none() {
        command.env(key, value);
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

impl Session {
    /// Wraps a started process. The prompt is sent once initialize succeeds.
    fn new(mut child: Child, prompt: String) -> Self {
        let stdin = child.stdin.take();
        Self {
            child,
            stdin,
            request_counter: 0,
            initialize_request_id: String::new(),
            prompt: Some(prompt),
            session_state: None,
            result_received: false,
        }
    }

    /// Sends the initialize control request that opens the control protocol.
    async fn initialize(&mut self) -> io::Result<()> {
        self.initialize_request_id = self
            .send_control_request(json!({ "subtype": "initialize", "hooks": null }))
            .await?;
        Ok(())
    }

    /// Reacts to one message from `claude` the way the SDK's `Query` does.
    async fn on_message(&mut self, raw: &Value) -> io::Result<()> {
        match (str_at(raw, "/type"), str_at(raw, "/subtype")) {
            ("control_response", _)
                if str_at(raw, "/response/request_id") == self.initialize_request_id =>
            {
                self.send_prompt().await
            }
            ("control_request", _) => self.answer_control_request(raw).await,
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

    /// Sends the prompt as a user message, in the SDK's one-shot shape.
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

    /// Answers a control request: allows `can_use_tool` with its original
    /// input and rejects any subtype this proof does not support.
    async fn answer_control_request(&mut self, raw: &Value) -> io::Result<()> {
        let request_id = str_at(raw, "/request_id");
        let response = match str_at(raw, "/request/subtype") {
            "can_use_tool" => json!({
                "subtype": "success",
                "request_id": request_id,
                "response": {
                    "behavior": "allow",
                    "updatedInput": raw.pointer("/request/input").cloned().unwrap_or_default(),
                },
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

    /// A result ends the turn. Without session state, it also ends the run.
    fn on_result(&mut self) {
        self.result_received = true;
        if matches!(self.session_state.as_deref(), None | Some("idle")) {
            self.end_input();
        }
    }

    /// The run ends when `claude` reports `idle` after a result.
    fn on_session_state(&mut self, state: &str) {
        self.session_state = Some(state.to_owned());
        if state == "idle" && self.result_received {
            self.end_input();
        }
    }

    /// Sends a control request with an SDK-style id and returns the id.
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

    /// Stops the process like the Python SDK's `close()`: close stdin, wait,
    /// send SIGTERM, wait, then kill.
    async fn close(mut self) -> io::Result<()> {
        self.end_input();
        if let Some(status) = wait_for_exit(&mut self.child).await? {
            println!("claude exited: {status}");
            return Ok(());
        }
        terminate(&mut self.child)?;
        if let Some(status) = wait_for_exit(&mut self.child).await? {
            println!("claude exited after SIGTERM: {status}");
            return Ok(());
        }
        self.child.kill().await?;
        println!("claude was killed");
        Ok(())
    }
}

/// Waits up to [`SHUTDOWN_GRACE`] for the process to exit.
async fn wait_for_exit(child: &mut Child) -> io::Result<Option<ExitStatus>> {
    timeout(SHUTDOWN_GRACE, child.wait()).await.ok().transpose()
}

/// Sends SIGTERM, as the SDKs do before they kill the process.
#[cfg(unix)]
fn terminate(child: &mut Child) -> io::Result<()> {
    use nix::{
        errno::Errno,
        sys::signal::{Signal, kill},
        unistd::Pid,
    };

    let Some(pid) = child.id() else {
        return Ok(());
    };
    let pid = Pid::from_raw(i32::try_from(pid).map_err(io::Error::other)?);
    match kill(pid, Signal::SIGTERM) {
        Ok(()) | Err(Errno::ESRCH) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Windows has no SIGTERM. The SDKs terminate the process there instead.
#[cfg(windows)]
fn terminate(child: &mut Child) -> io::Result<()> {
    child.start_kill()
}

/// A random number for request ids, as the SDK's `os.urandom(4)`.
fn random_u32() -> u32 {
    RandomState::new().hash_one(()) as u32
}

/// Maps one raw `claude` stream-json line to zero or more session events.
fn to_session_events(raw: &Value) -> Vec<SessionEvent> {
    match (str_at(raw, "/type"), str_at(raw, "/subtype")) {
        ("system", "init") => vec![SessionEvent::Started {
            session_id: str_at(raw, "/session_id").to_owned(),
            model: str_at(raw, "/model").to_owned(),
        }],
        ("assistant", _) => assistant_events(raw),
        ("user", _) => tool_result_events(raw),
        ("control_request", _) if str_at(raw, "/request/subtype") == "can_use_tool" => {
            vec![SessionEvent::PermissionRequest {
                request_id: str_at(raw, "/request_id").to_owned(),
                tool_name: str_at(raw, "/request/tool_name").to_owned(),
                input: raw.pointer("/request/input").cloned().unwrap_or_default(),
            }]
        }
        ("result", _) => result_events(raw),
        (raw_type, _) => vec![SessionEvent::Other {
            raw_type: raw_type.to_owned(),
        }],
    }
}

/// Text and tool calls from an assistant message.
fn assistant_events(raw: &Value) -> Vec<SessionEvent> {
    content_blocks(raw)
        .iter()
        .filter_map(|block| match str_at(block, "/type") {
            "text" => Some(SessionEvent::Message {
                text: str_at(block, "/text").to_owned(),
            }),
            "tool_use" => Some(SessionEvent::ToolCall {
                id: str_at(block, "/id").to_owned(),
                name: str_at(block, "/name").to_owned(),
                input: block.get("input").cloned().unwrap_or_default(),
            }),
            _ => None,
        })
        .collect()
}

/// Tool results that `claude` reports back as a user message.
fn tool_result_events(raw: &Value) -> Vec<SessionEvent> {
    content_blocks(raw)
        .iter()
        .filter(|block| str_at(block, "/type") == "tool_result")
        .map(|block| SessionEvent::ToolResult {
            id: str_at(block, "/tool_use_id").to_owned(),
            is_error: block["is_error"].as_bool().unwrap_or(false),
        })
        .collect()
}

/// Usage and the end of the turn from a `result` line.
fn result_events(raw: &Value) -> Vec<SessionEvent> {
    vec![
        SessionEvent::Usage {
            input_tokens: raw["usage"]["input_tokens"].as_u64().unwrap_or(0),
            output_tokens: raw["usage"]["output_tokens"].as_u64().unwrap_or(0),
            cache_read_input_tokens: raw["usage"]["cache_read_input_tokens"]
                .as_u64()
                .unwrap_or(0),
            cache_creation_input_tokens: raw["usage"]["cache_creation_input_tokens"]
                .as_u64()
                .unwrap_or(0),
            session_cost_usd: raw["total_cost_usd"].as_f64(),
        },
        SessionEvent::Done {
            is_error: raw["is_error"].as_bool().unwrap_or(false),
        },
    ]
}

/// The content blocks of a message, or none if the content is plain text.
fn content_blocks(raw: &Value) -> &[Value] {
    raw.pointer("/message/content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The string at a JSON pointer, or `""` if it is missing.
fn str_at<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}
