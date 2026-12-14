//! Checks the new-session form and asks the runner to start the session.

use std::fmt;
use std::path::Path;

use hexe_shared::RUNNER_NAME;
use hexe_shared::protocol::sessions::{
    SESSION_EVENT, SESSION_START, SessionEvent, SessionEventKind, SessionEventParams,
    SessionStartParams, SessionStartResult,
};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::rpc::{CallError, Connection};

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
        }
    }
}

/// A session the runner started, and its events to come.
#[derive(Debug)]
pub struct StartedSession {
    /// The runner's answer to `sessions/start`.
    pub result: SessionStartResult,
    /// The events of the session.
    pub events: SessionEvents,
}

/// The events of one session, read from the `sessions/event` notifications of its connection.
#[derive(Debug)]
pub struct SessionEvents {
    session_id: String,
    notifications: mpsc::UnboundedReceiver<Value>,
    exited: bool,
}

impl SessionEvents {
    /// The id of the session.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The next event of the session. `None` after `exited`, which is always the last event,
    /// or when the connection has closed. Skips the events of other sessions and notifications
    /// that are not session events.
    pub async fn next(&mut self) -> Option<SessionEvent> {
        while !self.exited {
            let params = self.notifications.recv().await?;
            if let Some(event) = self.event_of_this_session(params) {
                self.exited = matches!(event.kind, SessionEventKind::Exited { .. });
                return Some(event);
            }
        }
        None
    }

    /// The event that `params` carries, if it is an event of this session. Events of other
    /// sessions are skipped before they are decoded.
    fn event_of_this_session(&self, params: Value) -> Option<SessionEvent> {
        if params.get("sessionId").and_then(Value::as_str) != Some(self.session_id.as_str()) {
            return None;
        }
        let params: SessionEventParams = serde_json::from_value(params)
            .inspect_err(|error| eprintln!("skipping a {SESSION_EVENT} notification: {error}"))
            .ok()?;
        (params.session_id == self.session_id).then_some(params.event)
    }
}

/// The params of `sessions/start` for the form's project folder and first message, both sent as
/// they are. Blank fields count as empty. The runner checks that the folder exists.
///
/// # Errors
///
/// Fails when the folder or the message is empty, or when the folder is not an absolute path.
pub fn validate(project_path: &str, prompt: &str) -> Result<SessionStartParams, InvalidInput> {
    if project_path.trim().is_empty() {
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

/// Asks the runner behind `connection` to start a session with `params` and waits for its
/// answer, however long it takes, so a late answer is never lost. It subscribes to the session
/// events before it asks, so no event of the session is missed.
///
/// # Errors
///
/// Fails when there is no connection, when the call fails, or when the runner refuses the
/// session, for example because the project folder does not exist.
pub async fn start_session(
    connection: Option<Connection>,
    params: &SessionStartParams,
) -> Result<StartedSession, StartError> {
    let connection = connection.ok_or(StartError::NotConnected)?;
    let notifications = connection.subscribe(SESSION_EVENT);
    let result: SessionStartResult = connection
        .call(SESSION_START, params)
        .await
        .map_err(StartError::Call)?;
    let events = SessionEvents {
        session_id: result.session_id.clone(),
        notifications,
        exited: false,
    };
    Ok(StartedSession { result, events })
}

#[cfg(test)]
mod tests {
    use hexe_shared::jsonrpc::{ErrorObject, Notification, Request, Response};
    use hexe_shared::protocol::sessions::PROJECT_FOLDER_NOT_FOUND;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::net::unix::OwnedWriteHalf;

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
    fn validate_keeps_the_folder_as_it_is() {
        let validated = validate("/projects/hexe ", "Fix the build").unwrap();

        assert_eq!(validated.project_path, "/projects/hexe ");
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

        let started = start_session(Some(connection), &params()).await.unwrap();

        let request = answered.await.unwrap();
        assert_eq!(request.method, SESSION_START);
        assert_eq!(
            serde_json::from_value::<SessionStartParams>(request.params).unwrap(),
            params()
        );
        assert_eq!(started.result.session_id, "s1");
        assert_eq!(started.events.session_id(), "s1");
    }

    #[tokio::test]
    async fn start_session_shows_the_runner_error_message() {
        let message = "project folder /projects/hexe cannot be opened: No such file or directory";
        let error = ErrorObject::new(PROJECT_FOLDER_NOT_FOUND, message);
        let (connection, _answered) = connect_to_fake_runner(Err(error));

        let error = start_session(Some(connection), &params())
            .await
            .unwrap_err();

        assert!(
            matches!(&error, StartError::Call(CallError::Rpc(error)) if error.code == PROJECT_FOLDER_NOT_FOUND)
        );
        assert_eq!(error.to_string(), message);
    }

    /// A connection to a fake runner that starts the session `s1` and then sends `events`, as
    /// `(session id, event)` pairs, until it closes the connection, and the events of `s1`. The
    /// caller keeps the connection, as the endpoint does in the app.
    async fn start_on_fake_runner_that_sends(
        events: Vec<(&'static str, SessionEventKind)>,
    ) -> (Connection, SessionEvents) {
        let (client, runner) = UnixStream::pair().unwrap();
        let connection = Connection::open(client);
        tokio::spawn(async move {
            let (reader, mut writer) = runner.into_split();
            let mut lines = BufReader::new(reader).lines();
            let request: Request =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            let response = Response::new(Some(request.id), Ok(json!({"sessionId": "s1"})));
            let line = serde_json::to_string(&response).unwrap() + "\n";
            writer.write_all(line.as_bytes()).await.unwrap();
            for (session_id, kind) in events {
                send_event(&mut writer, session_id, kind).await;
            }
        });
        let started = start_session(Some(connection.clone()), &params())
            .await
            .unwrap();
        (connection, started.events)
    }

    async fn send_event(writer: &mut OwnedWriteHalf, session_id: &str, kind: SessionEventKind) {
        let params = SessionEventParams {
            session_id: session_id.to_owned(),
            event: SessionEvent {
                kind,
                raw: Value::Null,
            },
        };
        let notification = Notification::new(SESSION_EVENT, serde_json::to_value(params).unwrap());
        let line = serde_json::to_string(&notification).unwrap() + "\n";
        writer.write_all(line.as_bytes()).await.unwrap();
    }

    fn message(text: &str) -> SessionEventKind {
        SessionEventKind::Message {
            text: text.to_owned(),
            parent_tool_use_id: None,
        }
    }

    #[tokio::test]
    async fn session_events_skip_other_sessions_and_end_after_exited() {
        let (_connection, mut events) = start_on_fake_runner_that_sends(vec![
            ("s1", message("mine")),
            ("s2", message("theirs")),
            ("s1", SessionEventKind::Exited { exit_code: Some(0) }),
            ("s1", message("after the end")),
        ])
        .await;

        let first = events.next().await.unwrap();
        let second = events.next().await.unwrap();

        assert_eq!(first.kind, message("mine"));
        assert_eq!(second.kind, SessionEventKind::Exited { exit_code: Some(0) });
        assert_eq!(events.next().await, None);
    }

    #[tokio::test]
    async fn session_events_end_when_the_connection_closes() {
        let (_connection, mut events) =
            start_on_fake_runner_that_sends(vec![("s1", message("hi"))]).await;

        let first = events.next().await;

        assert_eq!(first.map(|event| event.kind), Some(message("hi")));
        assert_eq!(events.next().await, None);
    }

    #[tokio::test]
    async fn start_session_fails_without_a_connection() {
        let error = start_session(None, &params()).await.unwrap_err();

        assert!(matches!(error, StartError::NotConnected));
    }
}
