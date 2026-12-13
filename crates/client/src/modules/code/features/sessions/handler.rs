//! Checks the new-session form and asks the runner to start the session.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use hexe_shared::RUNNER_NAME;
use hexe_shared::protocol::sessions::{SESSION_START, SessionStartParams, SessionStartResult};

use crate::rpc::{CallError, Connection};

/// How long the client waits for the runner to answer `sessions/start`. The runner answers once
/// the agent process has started, which takes far less.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Why the form cannot start a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidInput {
    /// The project folder is empty.
    MissingProjectPath,
    /// The project folder is not an absolute path.
    RelativeProjectPath,
    /// The first message is empty.
    MissingPrompt,
}

impl fmt::Display for InvalidInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingProjectPath => write!(f, "Choose a project folder."),
            Self::RelativeProjectPath => write!(
                f,
                "The project folder must be an absolute path, such as /home/you/project. ~ is not expanded."
            ),
            Self::MissingPrompt => write!(f, "Write a first message for the agent."),
        }
    }
}

/// Why the runner did not start the session.
#[derive(Debug)]
pub enum StartError {
    /// The client has no connection to the runner.
    NotConnected,
    /// The call failed, or the runner refused the session.
    Call(CallError),
    /// The runner did not answer within [`START_TIMEOUT`].
    TimedOut,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected => write!(
                f,
                "{RUNNER_NAME} is not connected. Wait until the status bar says it is connected."
            ),
            Self::Call(CallError::Rpc(error)) => write!(f, "{}", error.message),
            Self::Call(error) => write!(f, "{error}"),
            Self::TimedOut => write!(
                f,
                "{RUNNER_NAME} did not answer in {} seconds. The session may still have started.",
                START_TIMEOUT.as_secs()
            ),
        }
    }
}

/// The params of `sessions/start` for the form's project folder, trimmed, and first message,
/// sent as it is. The runner checks that the folder exists.
///
/// # Errors
///
/// Fails when the folder or the message is empty, or when the folder is not an absolute path.
pub fn validate(project_path: &str, prompt: &str) -> Result<SessionStartParams, InvalidInput> {
    let project_path = project_path.trim();
    if project_path.is_empty() {
        return Err(InvalidInput::MissingProjectPath);
    }
    if !Path::new(project_path).is_absolute() {
        return Err(InvalidInput::RelativeProjectPath);
    }
    if prompt.trim().is_empty() {
        return Err(InvalidInput::MissingPrompt);
    }
    Ok(SessionStartParams {
        project_path: project_path.to_owned(),
        prompt: prompt.to_owned(),
    })
}

/// Asks the runner behind `connection` to start a session with `params`, giving up after
/// [`START_TIMEOUT`]. Must run on the [`Runtime`](crate::rpc::Runtime), whose timer it uses.
///
/// # Errors
///
/// Fails when there is no connection, when the call fails, when the runner refuses the session,
/// for example because the project folder does not exist, or when it does not answer in time.
pub async fn start_session(
    connection: Option<Connection>,
    params: SessionStartParams,
) -> Result<SessionStartResult, StartError> {
    let connection = connection.ok_or(StartError::NotConnected)?;
    call_start(&connection, params, START_TIMEOUT).await
}

/// Calls `sessions/start` on `connection`, giving up after `limit`.
async fn call_start(
    connection: &Connection,
    params: SessionStartParams,
    limit: Duration,
) -> Result<SessionStartResult, StartError> {
    tokio::time::timeout(limit, connection.call(SESSION_START, params))
        .await
        .map_err(|_| StartError::TimedOut)?
        .map_err(StartError::Call)
}

#[cfg(test)]
mod tests {
    use hexe_shared::jsonrpc::{ErrorObject, Request, Response};
    use hexe_shared::protocol::sessions::PROJECT_FOLDER_NOT_FOUND;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    use super::*;

    /// A connection to a fake runner that answers the first request with `result`. The fake
    /// runner hands back the request it received.
    fn connect_to_fake_runner(
        result: Result<Value, ErrorObject>,
    ) -> (Connection, tokio::task::JoinHandle<Request>) {
        let (client, runner) = UnixStream::pair().unwrap();
        let answered = tokio::spawn(answer_first_request(runner, result));
        (Connection::open(client), answered)
    }

    async fn answer_first_request(
        runner: UnixStream,
        result: Result<Value, ErrorObject>,
    ) -> Request {
        let (reader, mut writer) = runner.into_split();
        let line = BufReader::new(reader)
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        let request: Request = serde_json::from_str(&line).unwrap();
        let response = Response::new(Some(request.id.clone()), result);
        let line = serde_json::to_string(&response).unwrap() + "\n";
        writer.write_all(line.as_bytes()).await.unwrap();
        request
    }

    fn params() -> SessionStartParams {
        SessionStartParams {
            project_path: "/projects/hexe".to_owned(),
            prompt: "Fix the build".to_owned(),
        }
    }

    #[test]
    fn validate_trims_the_folder() {
        let validated = validate("  /projects/hexe \n", "Fix the build").unwrap();

        assert_eq!(validated, params());
    }

    #[test]
    fn validate_keeps_the_message_as_it_is() {
        let message = "    indented code\nFix it\n";

        let validated = validate("/projects/hexe", message).unwrap();

        assert_eq!(validated.prompt, message);
    }

    #[test]
    fn validate_rejects_an_empty_folder() {
        assert_eq!(
            validate("   ", "Fix the build"),
            Err(InvalidInput::MissingProjectPath)
        );
    }

    #[test]
    fn validate_rejects_a_relative_folder() {
        assert_eq!(
            validate("projects/hexe", "Fix the build"),
            Err(InvalidInput::RelativeProjectPath)
        );
    }

    #[test]
    fn validate_rejects_an_empty_message() {
        assert_eq!(
            validate("/projects/hexe", " \n "),
            Err(InvalidInput::MissingPrompt)
        );
    }

    #[tokio::test]
    async fn start_session_sends_the_params_and_returns_the_session_id() {
        let (connection, answered) = connect_to_fake_runner(Ok(json!({"sessionId": "s1"})));

        let result = start_session(Some(connection), params()).await.unwrap();

        let request = answered.await.unwrap();
        assert_eq!(request.method, SESSION_START);
        assert_eq!(
            serde_json::from_value::<SessionStartParams>(request.params).unwrap(),
            params()
        );
        assert_eq!(result.session_id, "s1");
    }

    #[tokio::test]
    async fn start_session_shows_the_runner_error_message() {
        let message = "project folder /projects/hexe cannot be opened: No such file or directory";
        let error = ErrorObject::new(PROJECT_FOLDER_NOT_FOUND, message);
        let (connection, _answered) = connect_to_fake_runner(Err(error));

        let error = start_session(Some(connection), params()).await.unwrap_err();

        assert!(
            matches!(&error, StartError::Call(CallError::Rpc(error)) if error.code == PROJECT_FOLDER_NOT_FOUND)
        );
        assert_eq!(error.to_string(), message);
    }

    #[tokio::test]
    async fn start_session_fails_without_a_connection() {
        let error = start_session(None, params()).await.unwrap_err();

        assert!(matches!(error, StartError::NotConnected));
    }

    #[tokio::test]
    async fn start_times_out_when_the_runner_does_not_answer() {
        let (client, _silent_runner) = UnixStream::pair().unwrap();
        let connection = Connection::open(client);

        let error = call_start(&connection, params(), Duration::from_millis(50))
            .await
            .unwrap_err();

        assert!(matches!(error, StartError::TimedOut));
    }
}
