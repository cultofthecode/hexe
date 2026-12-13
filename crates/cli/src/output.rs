//! Text and `--json` output, error codes and exit codes of the `hexe` binary.
//!
//! Agents depend on the JSON output and the exit codes. A change to them is a breaking change.

use serde::Serialize;
use serde_json::json;

/// How a command prints its result and its errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Json,
}

impl Format {
    /// Picks the format from the `--json` flag.
    pub(crate) fn from_json_flag(json: bool) -> Self {
        if json { Self::Json } else { Self::Text }
    }
}

/// The kind of a failure. Agents read it as `error.code` and as the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    /// An unexpected failure, such as writing the config file.
    Internal,
    /// Bad arguments, name or URL.
    Usage,
    /// No saved server has the given name.
    ServerNotFound,
    /// The server cannot be reached, or the handshake fails.
    ConnectionFailed,
    /// The server answered with a JSON-RPC error.
    ServerError,
}

impl ErrorCode {
    /// The process exit code for this kind of failure.
    pub(crate) fn exit_code(self) -> u8 {
        match self {
            Self::Internal => 1,
            Self::Usage => 2,
            Self::ServerNotFound => 3,
            Self::ConnectionFailed => 4,
            Self::ServerError => 5,
        }
    }

    /// The `error.code` value in `--json` output.
    fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::Usage => "usage",
            Self::ServerNotFound => "server_not_found",
            Self::ConnectionFailed => "connection_failed",
            Self::ServerError => "server_error",
        }
    }
}

/// A failed command: what went wrong and a message for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliError {
    pub(crate) code: ErrorCode,
    pub(crate) message: String,
}

impl CliError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Renders a successful result: `text` for people, `value` as one line of JSON for agents.
pub(crate) fn success(format: Format, value: &impl Serialize, text: String) -> String {
    match format {
        Format::Text => text,
        Format::Json => {
            serde_json::to_string(value).expect("invariant: output types always serialize")
        }
    }
}

/// Renders an error for stderr.
pub(crate) fn failure(format: Format, error: &CliError) -> String {
    match format {
        Format::Text => format!("error: {}", error.message),
        Format::Json => json!({
            "error": {"code": error.code.as_str(), "message": error.message}
        })
        .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn exit_codes_are_fixed() {
        let codes = [
            ErrorCode::Internal,
            ErrorCode::Usage,
            ErrorCode::ServerNotFound,
            ErrorCode::ConnectionFailed,
            ErrorCode::ServerError,
        ];

        let exit_codes: Vec<u8> = codes.into_iter().map(ErrorCode::exit_code).collect();

        assert_eq!(exit_codes, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn json_failure_has_code_and_message() {
        let error = CliError::new(ErrorCode::ServerNotFound, "no saved server named 'foo'");

        let rendered = failure(Format::Json, &error);

        let value: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(
            value,
            json!({"error": {"code": "server_not_found", "message": "no saved server named 'foo'"}})
        );
    }

    #[test]
    fn text_failure_starts_with_error() {
        let error = CliError::new(ErrorCode::Usage, "bad name");

        let rendered = failure(Format::Text, &error);

        assert_eq!(rendered, "error: bad name");
    }

    #[test]
    fn success_prints_text_or_json() {
        let value = json!({"name": "team"});

        let text = success(Format::Text, &value, "Default server: team".into());
        let json = success(Format::Json, &value, "Default server: team".into());

        assert_eq!(text, "Default server: team");
        assert_eq!(json, r#"{"name":"team"}"#);
    }
}
