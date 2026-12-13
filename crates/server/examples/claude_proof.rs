//! Throwaway proof for HEX-8: the runner starts the unmodified `claude`
//! binary, talks to it over stream-json and maps its output to the shared
//! session events. HEX-9 replaces it with the adapter in `agents/`.
//!
//! Run it with `cargo run -p hexe-server --example claude_proof -- <dir> <prompt>`.
//! It allows every permission request, so point it at a scratch directory.

use std::{io, process::Stdio, time::Duration};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    time::timeout,
};

/// How long `claude` gets to exit after its stdin closes before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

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
        cost_usd: Option<f64>,
    },
    Done {
        is_error: bool,
    },
    Other {
        raw_type: String,
    },
}

/// Starts `claude`, sends one prompt, prints the session events and stops it.
#[tokio::main]
async fn main() -> io::Result<()> {
    let (dir, prompt) = parse_args()?;
    let mut child = spawn_claude(&dir)?;
    let mut stdin = child.stdin.take().expect("invariant: stdin is piped");
    let stdout = child.stdout.take().expect("invariant: stdout is piped");
    let mut lines = BufReader::new(stdout).lines();

    send(&mut stdin, &initialize_request()).await?;
    send(&mut stdin, &user_message(&prompt)).await?;

    while let Some(line) = lines.next_line().await? {
        let Ok(raw) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        for event in to_session_events(&raw) {
            println!("{event:?}");
            match event {
                SessionEvent::PermissionRequest {
                    request_id, input, ..
                } => send(&mut stdin, &allow(&request_id, &input)).await?,
                SessionEvent::Done { .. } => return stop(child, stdin).await,
                _ => {}
            }
        }
    }
    stop(child, stdin).await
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

/// Starts the unmodified `claude` binary in stream-json mode, with the
/// user's own environment and sign-in, and permission prompts on stdio.
fn spawn_claude(dir: &str) -> io::Result<Child> {
    Command::new("claude")
        .args([
            "--print",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--permission-prompt-tool",
            "stdio",
        ])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
}

/// Stops the session: interrupts the turn, closes stdin so `claude` exits
/// on its own, and kills it only if it does not exit in time.
async fn stop(mut child: Child, mut stdin: ChildStdin) -> io::Result<()> {
    let _ = send(&mut stdin, &interrupt_request()).await;
    drop(stdin);
    match timeout(STOP_TIMEOUT, child.wait()).await {
        Ok(status) => println!("claude exited: {}", status?),
        Err(_) => {
            child.kill().await?;
            println!("claude did not exit in time and was killed");
        }
    }
    Ok(())
}

/// Writes one JSON message as a line to `claude`'s stdin.
async fn send(stdin: &mut ChildStdin, message: &Value) -> io::Result<()> {
    let mut line = message.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await
}

/// The control request that opens the SDK control protocol.
fn initialize_request() -> Value {
    json!({
        "type": "control_request",
        "request_id": "hexe-initialize",
        "request": { "subtype": "initialize", "hooks": null },
    })
}

/// The control request that stops the current turn.
fn interrupt_request() -> Value {
    json!({
        "type": "control_request",
        "request_id": "hexe-interrupt",
        "request": { "subtype": "interrupt" },
    })
}

/// A user turn with a plain-text prompt.
fn user_message(prompt: &str) -> Value {
    json!({
        "type": "user",
        "message": { "role": "user", "content": prompt },
        "parent_tool_use_id": null,
        "session_id": "default",
    })
}

/// The answer that allows a `can_use_tool` request with its original input.
fn allow(request_id: &str, input: &Value) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": { "behavior": "allow", "updatedInput": input },
        },
    })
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
            cost_usd: raw["total_cost_usd"].as_f64(),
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
