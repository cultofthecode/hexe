//! Minimal JSON-RPC 2.0 message types.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Error code for invalid JSON received by the server.
pub const PARSE_ERROR: i64 = -32700;
/// Error code for a method that does not exist.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// Error code for invalid method parameters.
pub const INVALID_PARAMS: i64 = -32602;

/// The JSON-RPC protocol version, always serialized as `"2.0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Version {
    #[serde(rename = "2.0")]
    V2,
}

/// Identifier that pairs a response with its request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    String(String),
}

/// A call that expects a response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: Version,
    pub id: RequestId,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Request {
    pub fn new(id: RequestId, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: Version::V2,
            id,
            method: method.into(),
            params,
        }
    }
}

/// A message that expects no response, such as the events of a session that the runner pushes to
/// the client. It has no `id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notification {
    pub jsonrpc: Version,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Notification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: Version::V2,
            method: method.into(),
            params,
        }
    }
}

/// The answer to a request: either a result or an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: Version,
    pub id: Option<RequestId>,
    #[serde(flatten)]
    pub outcome: Outcome,
}

impl Response {
    pub fn new(id: Option<RequestId>, result: Result<Value, ErrorObject>) -> Self {
        let outcome = match result {
            Ok(value) => Outcome::Result(value),
            Err(error) => Outcome::Error(error),
        };
        Self {
            jsonrpc: Version::V2,
            id,
            outcome,
        }
    }

    pub fn into_result(self) -> Result<Value, ErrorObject> {
        match self.outcome {
            Outcome::Result(value) => Ok(value),
            Outcome::Error(error) => Err(error),
        }
    }
}

/// The `result` or `error` member of a response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Outcome {
    #[serde(rename = "result")]
    Result(Value),
    #[serde(rename = "error")]
    Error(ErrorObject),
}

/// A JSON-RPC error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorObject {
    pub code: i64,
    pub message: String,
}

impl ErrorObject {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ErrorObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON-RPC error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for ErrorObject {}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn success_response_uses_result_member() {
        let response = Response::new(Some(RequestId::Number(1)), Ok(json!("ok")));

        let value = serde_json::to_value(&response).unwrap();

        assert_eq!(value, json!({"jsonrpc": "2.0", "id": 1, "result": "ok"}));
    }

    #[test]
    fn error_response_uses_error_member() {
        let response = Response::new(None, Err(ErrorObject::new(PARSE_ERROR, "bad json")));

        let value = serde_json::to_value(&response).unwrap();

        assert_eq!(
            value,
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "bad json"}})
        );
    }

    #[test]
    fn notification_has_no_id() {
        let notification = Notification::new("sessions/event", json!({"sessionId": "s1"}));

        let value = serde_json::to_value(&notification).unwrap();

        assert_eq!(
            value,
            json!({"jsonrpc": "2.0", "method": "sessions/event", "params": {"sessionId": "s1"}})
        );
    }

    #[test]
    fn request_is_not_a_notification() {
        let text = r#"{"jsonrpc": "2.0", "id": 1, "method": "initialize"}"#;

        assert!(serde_json::from_str::<Notification>(text).is_err());
    }

    #[test]
    fn request_with_wrong_version_is_rejected() {
        let text = r#"{"jsonrpc": "1.0", "id": 1, "method": "initialize"}"#;

        assert!(serde_json::from_str::<Request>(text).is_err());
    }
}
