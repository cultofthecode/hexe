//! Maps `claude` stream-json messages to [`SessionEvent`]s.

use hexe_shared::protocol::sessions::{SessionEvent, SessionEventKind};
use serde_json::Value;

/// Turns each message of one `claude` process into session events. It remembers whether
/// `started` was sent, because `claude` may send `system` `init` at the start of every turn.
#[derive(Debug, Default)]
pub(super) struct EventMapper {
    started: bool,
}

impl EventMapper {
    /// The events of one message. Each carries the whole message as its raw event. A message
    /// that maps to no event becomes one [`SessionEventKind::Other`], so no message is lost.
    pub(super) fn map(&mut self, raw: Value) -> Vec<SessionEvent> {
        let mut kinds = self.kinds(&raw);
        if kinds.is_empty() {
            kinds.push(SessionEventKind::Other);
        }
        kinds
            .into_iter()
            .map(|kind| SessionEvent {
                kind,
                raw: raw.clone(),
            })
            .collect()
    }

    /// The kinds of event one message maps to.
    fn kinds(&mut self, raw: &Value) -> Vec<SessionEventKind> {
        match (str_at(raw, "/type"), str_at(raw, "/subtype")) {
            ("system", "init") => self.started(raw),
            ("assistant", _) => assistant_kinds(raw),
            ("user", _) => tool_result_kinds(raw),
            ("control_request", _) if str_at(raw, "/request/subtype") == "can_use_tool" => {
                vec![permission_request(raw)]
            }
            ("control_cancel_request", _) => vec![SessionEventKind::PermissionCancelled {
                request_id: str_at(raw, "/request_id").to_owned(),
            }],
            ("result", _) => result_kinds(raw),
            _ => Vec::new(),
        }
    }

    /// `started` for the first `init` of the session, nothing for later ones.
    fn started(&mut self, raw: &Value) -> Vec<SessionEventKind> {
        if self.started {
            return Vec::new();
        }
        self.started = true;
        vec![SessionEventKind::Started {
            agent_session_id: str_at(raw, "/session_id").to_owned(),
            model: str_at(raw, "/model").to_owned(),
        }]
    }
}

/// The event the runner sends when the `claude` process has ended.
pub(super) fn exited(exit_code: Option<i32>) -> SessionEvent {
    SessionEvent {
        kind: SessionEventKind::Exited { exit_code },
        raw: Value::Null,
    }
}

/// Text and tool calls from an assistant message.
fn assistant_kinds(raw: &Value) -> Vec<SessionEventKind> {
    let parent_tool_use_id = parent_tool_use_id(raw);
    content_blocks(raw)
        .iter()
        .filter_map(|block| match str_at(block, "/type") {
            "text" => Some(SessionEventKind::Message {
                text: str_at(block, "/text").to_owned(),
                parent_tool_use_id: parent_tool_use_id.clone(),
            }),
            "tool_use" => Some(SessionEventKind::ToolCall {
                id: str_at(block, "/id").to_owned(),
                name: str_at(block, "/name").to_owned(),
                input: block.get("input").cloned().unwrap_or_default(),
                parent_tool_use_id: parent_tool_use_id.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// Tool results that `claude` reports back as a user message.
fn tool_result_kinds(raw: &Value) -> Vec<SessionEventKind> {
    let parent_tool_use_id = parent_tool_use_id(raw);
    content_blocks(raw)
        .iter()
        .filter(|block| str_at(block, "/type") == "tool_result")
        .map(|block| SessionEventKind::ToolResult {
            id: str_at(block, "/tool_use_id").to_owned(),
            is_error: block["is_error"].as_bool().unwrap_or(false),
            parent_tool_use_id: parent_tool_use_id.clone(),
        })
        .collect()
}

/// A `can_use_tool` control request.
fn permission_request(raw: &Value) -> SessionEventKind {
    SessionEventKind::PermissionRequest {
        request_id: str_at(raw, "/request_id").to_owned(),
        tool_name: str_at(raw, "/request/tool_name").to_owned(),
        input: raw.pointer("/request/input").cloned().unwrap_or_default(),
    }
}

/// Usage and the end of the turn from a `result` message.
fn result_kinds(raw: &Value) -> Vec<SessionEventKind> {
    let usage = &raw["usage"];
    vec![
        SessionEventKind::Usage {
            input_tokens: usage["input_tokens"].as_u64().unwrap_or(0),
            output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
            cache_read_input_tokens: usage["cache_read_input_tokens"].as_u64().unwrap_or(0),
            cache_creation_input_tokens: usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
            session_cost_usd: raw["total_cost_usd"].as_f64(),
        },
        SessionEventKind::Done {
            is_error: raw["is_error"].as_bool().unwrap_or(false),
        },
    ]
}

/// The tool call that started the subagent that sent the message, or `None` for the main agent.
fn parent_tool_use_id(raw: &Value) -> Option<String> {
    raw.get("parent_tool_use_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The content blocks of a message, or none if the content is plain text.
fn content_blocks(raw: &Value) -> &[Value] {
    raw.pointer("/message/content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The string at a JSON pointer, or `""` if it is missing.
pub(super) fn str_at<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn kinds(mapper: &mut EventMapper, raw: Value) -> Vec<SessionEventKind> {
        mapper
            .map(raw)
            .into_iter()
            .map(|event| event.kind)
            .collect()
    }

    #[test]
    fn started_is_sent_once_per_session() {
        let mut mapper = EventMapper::default();
        let init = json!({"type": "system", "subtype": "init", "session_id": "s1", "model": "m"});

        let first = kinds(&mut mapper, init.clone());
        let second = kinds(&mut mapper, init);

        assert_eq!(
            first,
            vec![SessionEventKind::Started {
                agent_session_id: "s1".to_string(),
                model: "m".to_string()
            }]
        );
        assert_eq!(second, vec![SessionEventKind::Other]);
    }

    #[test]
    fn subagent_messages_carry_parent_tool_use_id() {
        let mut mapper = EventMapper::default();
        let raw = json!({
            "type": "assistant",
            "parent_tool_use_id": "toolu_task",
            "message": {"content": [
                {"type": "text", "text": "hi"},
                {"type": "tool_use", "id": "toolu_2", "name": "Read", "input": {"path": "a"}}
            ]}
        });

        let kinds = kinds(&mut mapper, raw);

        assert_eq!(
            kinds,
            vec![
                SessionEventKind::Message {
                    text: "hi".to_string(),
                    parent_tool_use_id: Some("toolu_task".to_string())
                },
                SessionEventKind::ToolCall {
                    id: "toolu_2".to_string(),
                    name: "Read".to_string(),
                    input: json!({"path": "a"}),
                    parent_tool_use_id: Some("toolu_task".to_string())
                }
            ]
        );
    }

    #[test]
    fn main_agent_tool_results_have_no_parent() {
        let mut mapper = EventMapper::default();
        let raw = json!({
            "type": "user",
            "parent_tool_use_id": null,
            "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_2", "is_error": true}]}
        });

        let kinds = kinds(&mut mapper, raw);

        assert_eq!(
            kinds,
            vec![SessionEventKind::ToolResult {
                id: "toolu_2".to_string(),
                is_error: true,
                parent_tool_use_id: None
            }]
        );
    }

    #[test]
    fn permission_request_and_cancel_are_mapped() {
        let mut mapper = EventMapper::default();
        let request = json!({
            "type": "control_request",
            "request_id": "r1",
            "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}}
        });
        let cancel = json!({"type": "control_cancel_request", "request_id": "r1"});

        let requested = kinds(&mut mapper, request);
        let cancelled = kinds(&mut mapper, cancel);

        assert_eq!(
            requested,
            vec![SessionEventKind::PermissionRequest {
                request_id: "r1".to_string(),
                tool_name: "Bash".to_string(),
                input: json!({"command": "ls"})
            }]
        );
        assert_eq!(
            cancelled,
            vec![SessionEventKind::PermissionCancelled {
                request_id: "r1".to_string()
            }]
        );
    }

    #[test]
    fn result_maps_to_usage_and_done() {
        let mut mapper = EventMapper::default();
        let raw = json!({
            "type": "result",
            "is_error": false,
            "usage": {"input_tokens": 3, "output_tokens": 5},
            "total_cost_usd": 0.25
        });

        let kinds = kinds(&mut mapper, raw);

        assert_eq!(
            kinds,
            vec![
                SessionEventKind::Usage {
                    input_tokens: 3,
                    output_tokens: 5,
                    cache_read_input_tokens: 0,
                    cache_creation_input_tokens: 0,
                    session_cost_usd: Some(0.25)
                },
                SessionEventKind::Done { is_error: false }
            ]
        );
    }

    #[test]
    fn message_without_events_keeps_its_raw_message() {
        let mut mapper = EventMapper::default();
        let raw = json!({"type": "assistant", "message": {"content": [{"type": "thinking"}]}});

        let events = mapper.map(raw.clone());

        assert_eq!(
            events,
            vec![SessionEvent {
                kind: SessionEventKind::Other,
                raw
            }]
        );
    }
}
