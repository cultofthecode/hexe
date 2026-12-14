//! The `sessions` slice: agent sessions that the runner starts and the events they emit.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Starts an agent session in a project folder with a first message.
pub const SESSION_START: &str = "sessions/start";

/// The notification that carries one [`SessionEvent`] of a session, with
/// [`SessionEventParams`]. The runner sends it to the connection that started the session, only
/// after the response to [`SESSION_START`], in the order the events happen. [`SessionEventKind::Exited`]
/// is always the last one.
pub const SESSION_EVENT: &str = "sessions/event";

/// Error code sent when the project folder does not exist or is not a folder.
pub const PROJECT_FOLDER_NOT_FOUND: i64 = -32001;

/// Error code sent when the runner cannot start the agent, for example because it is not
/// installed.
pub const AGENT_START_FAILED: i64 = -32002;

/// Parameters of [`SESSION_START`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStartParams {
    /// Absolute path of the project folder the agent works in.
    pub project_path: String,
    /// The first message the agent receives.
    pub prompt: String,
}

/// Result of [`SESSION_START`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStartResult {
    /// The id the runner gave the session. It is not the agent's own session id, which
    /// [`SessionEventKind::Started`] carries.
    pub session_id: String,
}

/// Parameters of the [`SESSION_EVENT`] notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventParams {
    /// The id the runner gave the session in [`SessionStartResult`].
    pub session_id: String,
    /// What happened.
    pub event: SessionEvent,
}

/// One event of a running session. Every agent adapter emits the same events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionEvent {
    /// What happened.
    #[serde(flatten)]
    pub kind: SessionEventKind,
    /// The agent's own message the event comes from, so no detail is lost. `null` for
    /// [`SessionEventKind::Exited`], which the runner creates itself.
    pub raw: Value,
}

/// The kinds of [`SessionEvent`].
///
/// `parent_tool_use_id` is set when a subagent sends the message: it is the id of the tool call
/// that started the subagent. It is `None` for the main agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SessionEventKind {
    /// The agent is ready. Sent once per session.
    Started {
        agent_session_id: String,
        model: String,
    },
    /// Text from the agent.
    Message {
        text: String,
        parent_tool_use_id: Option<String>,
    },
    /// The agent calls a tool.
    ToolCall {
        id: String,
        name: String,
        input: Value,
        parent_tool_use_id: Option<String>,
    },
    /// A tool call ended.
    ToolResult {
        id: String,
        is_error: bool,
        parent_tool_use_id: Option<String>,
    },
    /// The agent asks to use a tool and waits for an answer.
    PermissionRequest {
        request_id: String,
        tool_name: String,
        input: Value,
    },
    /// The agent withdrew a permission request. It expects no answer.
    PermissionCancelled { request_id: String },
    /// Tokens of the turn, and the running cost of the session.
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        cache_read_input_tokens: u64,
        cache_creation_input_tokens: u64,
        session_cost_usd: Option<f64>,
    },
    /// The turn ended, with or without an error.
    Done { is_error: bool },
    /// The agent process ended. Always the last event of a session, also after a crash or a
    /// failed sign-in. `exit_code` is `None` when a signal ended the process.
    Exited { exit_code: Option<i32> },
    /// Any other message of the agent. Only [`SessionEvent::raw`] carries it.
    Other,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn session_event_puts_kind_fields_next_to_raw() {
        let event = SessionEvent {
            kind: SessionEventKind::Message {
                text: "hi".to_string(),
                parent_tool_use_id: Some("toolu_1".to_string()),
            },
            raw: json!({"type": "assistant"}),
        };

        let value = serde_json::to_value(&event).unwrap();

        assert_eq!(
            value,
            json!({
                "type": "message",
                "text": "hi",
                "parentToolUseId": "toolu_1",
                "raw": {"type": "assistant"}
            })
        );
    }

    #[test]
    fn session_event_params_nest_the_event() {
        let params = SessionEventParams {
            session_id: "s1".to_string(),
            event: SessionEvent {
                kind: SessionEventKind::Exited { exit_code: Some(0) },
                raw: Value::Null,
            },
        };

        let value = serde_json::to_value(&params).unwrap();

        assert_eq!(
            value,
            json!({
                "sessionId": "s1",
                "event": {"type": "exited", "exitCode": 0, "raw": null}
            })
        );
    }

    #[test]
    fn session_event_round_trips() {
        let event = SessionEvent {
            kind: SessionEventKind::Exited { exit_code: None },
            raw: Value::Null,
        };

        let text = serde_json::to_string(&event).unwrap();

        assert_eq!(serde_json::from_str::<SessionEvent>(&text).unwrap(), event);
    }
}
