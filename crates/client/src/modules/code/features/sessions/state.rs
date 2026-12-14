//! What the sessions slice shows: the started sessions with their output, the selected session,
//! the start in progress and the last error.

use std::path::Path;
use std::time::Duration;

use gpui::SharedString;
use hexe_shared::protocol::sessions::{SessionEventKind, SessionStartParams, SessionStartResult};

use super::handler::StartError;

/// How long a start runs before the form says that the runner is slow. The start keeps the send
/// button off until the runner answers, because the runner handles one request per connection at a
/// time: a second start would only queue behind it and could start the same session twice.
pub const SLOW_START_AFTER: Duration = Duration::from_secs(30);

/// Identifies one start, so the slow-start timer of an earlier start cannot mark a later one.
pub type StartId = u64;

/// How long the input of a tool call in the output gets before it is cut.
const TOOL_INPUT_MAX_CHARS: usize = 200;

/// A session the runner started, as the sidebar lists it, with its output so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    /// The id the runner gave the session.
    pub id: String,
    /// The project folder the agent works in.
    pub project_path: String,
    /// The first message the agent received.
    pub prompt: String,
    /// What the session has shown so far, oldest first.
    pub output: Vec<OutputEntry>,
    /// Whether the session still runs.
    pub status: SessionStatus,
}

/// Whether a session still runs, and how it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    /// The agent works, or waits for the end of its turn.
    Running,
    /// The agent process ended, with its exit code, or `None` when a signal ended it.
    Exited(Option<i32>),
    /// The connection to the runner closed before the agent exited. The client cannot tell
    /// what happens to the session.
    Disconnected,
}

/// One entry of a session's output in the main pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputEntry {
    /// What the entry shows.
    pub kind: OutputKind,
    /// The text of the entry.
    pub text: String,
    /// A subagent, not the main agent, produced it.
    pub from_subagent: bool,
}

/// The kinds of [`OutputEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// Text from the agent.
    Message,
    /// The agent calls a tool.
    ToolCall,
    /// A step of the session, such as its start or the end of a turn.
    Notice,
    /// Something failed, such as a tool call or a turn.
    Error,
}

impl SessionSummary {
    /// The name of the project folder, or its whole path when it has no name.
    pub fn project_name(&self) -> &str {
        folder_name(&self.project_path)
    }
}

/// The name of the folder at `path`, or the whole path when it has no name.
pub fn folder_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

/// The state of the sessions slice, shared by the new-session form and the session list. At most
/// one start runs at a time.
#[derive(Debug, Default)]
pub struct SessionsState {
    /// The started sessions, newest first.
    pub sessions: Vec<SessionSummary>,
    /// The id of the session the main pane shows, or `None` for the new-session form.
    pub selected: Option<String>,
    /// Why the last start, or the folder dialog, failed, if it did.
    pub error: Option<SharedString>,
    /// The start that waits for the runner, if one does.
    starting: Option<StartId>,
    /// The id of the latest start.
    last_start: StartId,
    /// The start in progress has run longer than [`SLOW_START_AFTER`].
    is_slow: bool,
}

impl SessionsState {
    /// Whether a start waits for the runner. The send button stays off while it does.
    pub fn is_starting(&self) -> bool {
        self.starting.is_some()
    }

    /// Whether the start in progress has run longer than [`SLOW_START_AFTER`].
    pub fn is_slow(&self) -> bool {
        self.is_slow
    }

    /// Begins a start and clears the last error. Returns `None`, and changes nothing, while
    /// another start waits for the runner.
    pub fn begin_start(&mut self) -> Option<StartId> {
        if self.is_starting() {
            return None;
        }
        self.last_start += 1;
        self.starting = Some(self.last_start);
        self.error = None;
        Some(self.last_start)
    }

    /// Marks `start` as slow after [`SLOW_START_AFTER`]. Does nothing when `start` has
    /// already ended.
    pub fn mark_slow(&mut self, start: StartId) {
        if self.starting == Some(start) {
            self.is_slow = true;
        }
    }

    /// The session the main pane shows, if one is selected.
    pub fn selected_session(&self) -> Option<&SessionSummary> {
        let id = self.selected.as_deref()?;
        self.sessions.iter().find(|session| session.id == id)
    }

    /// Shows the session `id` in the main pane, or the new-session form for `None`.
    pub fn select(&mut self, id: Option<String>) {
        self.selected = id;
    }

    /// Adds `event` to the output of the session `id`, or records that its agent exited.
    pub fn apply_event(&mut self, id: &str, event: SessionEventKind) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        match event {
            SessionEventKind::Exited { exit_code } => {
                session.status = SessionStatus::Exited(exit_code)
            }
            event => session.output.extend(output_entry(event)),
        }
    }

    /// Records that no more events of the session `id` come. A session that has not exited has
    /// lost its connection.
    pub fn end_events(&mut self, id: &str) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        if session.status == SessionStatus::Running {
            session.status = SessionStatus::Disconnected;
        }
    }

    /// The session `id`, to change it.
    fn session_mut(&mut self, id: &str) -> Option<&mut SessionSummary> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }

    /// Ends `start`: lists the started session, or keeps the error to show it. A started session
    /// is shown only while the main pane shows the form, so a session the user chose meanwhile
    /// stays. An error brings the form back, because the form shows it.
    pub fn apply_start_result(
        &mut self,
        start: StartId,
        params: SessionStartParams,
        result: Result<SessionStartResult, StartError>,
    ) {
        if self.starting == Some(start) {
            self.starting = None;
            self.is_slow = false;
        }
        match result {
            Ok(started) => self.list(summary(started, params)),
            Err(error) => self.show_start_error(error),
        }
    }

    /// Lists `session` first, and shows it when the main pane shows the form.
    fn list(&mut self, session: SessionSummary) {
        if self.selected.is_none() {
            self.selected = Some(session.id.clone());
        }
        self.sessions.insert(0, session);
    }

    /// Shows the form with `error` as the reason the session did not start.
    fn show_start_error(&mut self, error: StartError) {
        self.selected = None;
        self.show_error(error);
    }

    /// Shows `error` as the reason the session did not start.
    pub fn show_error(&mut self, error: impl ToString) {
        self.error = Some(error.to_string().into());
    }
}

/// The summary of the session `started` with `params`.
fn summary(started: SessionStartResult, params: SessionStartParams) -> SessionSummary {
    SessionSummary {
        id: started.session_id,
        project_path: params.project_path,
        prompt: params.prompt,
        output: Vec::new(),
        status: SessionStatus::Running,
    }
}

/// The output entry that shows `event`, if the output shows it at all. Usage, withdrawn
/// permission requests, tool calls that succeeded and other messages show nothing.
fn output_entry(event: SessionEventKind) -> Option<OutputEntry> {
    let (kind, text, parent) = match event {
        SessionEventKind::Started { model, .. } => (
            OutputKind::Notice,
            format!("Claude Code started with {model}."),
            None,
        ),
        SessionEventKind::Message {
            text,
            parent_tool_use_id,
        } => (OutputKind::Message, text, parent_tool_use_id),
        SessionEventKind::ToolCall {
            name,
            input,
            parent_tool_use_id,
            ..
        } => (
            OutputKind::ToolCall,
            tool_call_text(&name, &input.to_string()),
            parent_tool_use_id,
        ),
        SessionEventKind::ToolResult {
            is_error: true,
            parent_tool_use_id,
            ..
        } => (
            OutputKind::Error,
            "The tool call failed.".to_owned(),
            parent_tool_use_id,
        ),
        SessionEventKind::PermissionRequest { tool_name, .. } => (
            OutputKind::Notice,
            format!(
                "Claude Code asked to use {tool_name}. Hexe denied it, because it cannot answer permission requests yet."
            ),
            None,
        ),
        SessionEventKind::Done { is_error: false } => {
            (OutputKind::Notice, "The turn ended.".to_owned(), None)
        }
        SessionEventKind::Done { is_error: true } => (
            OutputKind::Error,
            "The turn ended with an error.".to_owned(),
            None,
        ),
        _ => return None,
    };
    Some(OutputEntry {
        kind,
        text,
        from_subagent: parent.is_some(),
    })
}

/// The text of a call to the tool `name` with `input`, cut after [`TOOL_INPUT_MAX_CHARS`].
fn tool_call_text(name: &str, input: &str) -> String {
    let mut chars = input.chars();
    let shown: String = chars.by_ref().take(TOOL_INPUT_MAX_CHARS).collect();
    let cut = if chars.next().is_some() { "…" } else { "" };
    format!("{name} {shown}{cut}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(prompt: &str) -> SessionStartParams {
        SessionStartParams {
            project_path: "/projects/hexe".to_owned(),
            prompt: prompt.to_owned(),
        }
    }

    fn params_in(project_path: &str) -> SessionStartParams {
        SessionStartParams {
            project_path: project_path.to_owned(),
            prompt: "hi".to_owned(),
        }
    }

    fn started_result(id: &str) -> SessionStartResult {
        SessionStartResult {
            session_id: id.to_owned(),
        }
    }

    /// A state with the running session `s1`.
    fn state_with_session() -> SessionsState {
        let mut state = SessionsState::default();
        let start = state.begin_start().unwrap();
        state.apply_start_result(start, params("first"), started("s1"));
        state
    }

    fn message(text: &str, parent_tool_use_id: Option<&str>) -> SessionEventKind {
        SessionEventKind::Message {
            text: text.to_owned(),
            parent_tool_use_id: parent_tool_use_id.map(str::to_owned),
        }
    }

    #[test]
    fn a_started_session_is_selected() {
        let state = state_with_session();

        assert_eq!(
            state.selected_session().map(|session| session.id.as_str()),
            Some("s1")
        );
        assert_eq!(
            state.selected_session().unwrap().status,
            SessionStatus::Running
        );
    }

    #[test]
    fn a_start_that_ends_while_another_session_is_shown_keeps_that_session() {
        let mut state = state_with_session();
        let start = state.begin_start().unwrap();

        state.apply_start_result(start, params("second"), started("s2"));

        assert_eq!(state.sessions[0].id, "s2");
        assert_eq!(state.selected.as_deref(), Some("s1"));
    }

    #[test]
    fn a_failed_start_brings_the_form_back_with_its_error() {
        let mut state = state_with_session();
        let start = state.begin_start().unwrap();

        state.apply_start_result(start, params("second"), Err(StartError::NotConnected));

        assert_eq!(state.selected_session(), None);
        assert!(state.error.is_some());
    }

    #[test]
    fn selecting_none_shows_the_form() {
        let mut state = state_with_session();

        state.select(None);

        assert_eq!(state.selected_session(), None);
    }

    #[test]
    fn events_are_added_to_their_session_in_order() {
        let mut state = state_with_session();

        state.apply_event("s1", message("first", None));
        state.apply_event("s1", message("from a subagent", Some("toolu_1")));
        state.apply_event("s2", message("other session", None));

        let output = &state.sessions[0].output;
        assert_eq!(output.len(), 2);
        assert_eq!(output[0].text, "first");
        assert!(!output[0].from_subagent);
        assert!(output[1].from_subagent);
    }

    #[test]
    fn exited_ends_the_session_and_adds_no_entry() {
        let mut state = state_with_session();

        state.apply_event("s1", SessionEventKind::Exited { exit_code: Some(1) });
        state.end_events("s1");

        assert_eq!(state.sessions[0].status, SessionStatus::Exited(Some(1)));
        assert!(state.sessions[0].output.is_empty());
    }

    #[test]
    fn events_that_end_before_exited_mean_a_lost_connection() {
        let mut state = state_with_session();

        state.end_events("s1");

        assert_eq!(state.sessions[0].status, SessionStatus::Disconnected);
    }

    #[test]
    fn output_shows_the_steps_of_a_session() {
        let events = [
            SessionEventKind::Started {
                agent_session_id: "a1".to_owned(),
                model: "opus".to_owned(),
            },
            SessionEventKind::ToolCall {
                id: "toolu_1".to_owned(),
                name: "Bash".to_owned(),
                input: serde_json::json!({"command": "ls"}),
                parent_tool_use_id: None,
            },
            SessionEventKind::ToolResult {
                id: "toolu_1".to_owned(),
                is_error: false,
                parent_tool_use_id: None,
            },
            SessionEventKind::Done { is_error: true },
            SessionEventKind::Other,
        ];

        let entries: Vec<_> = events.into_iter().filter_map(output_entry).collect();

        let shown: Vec<_> = entries
            .iter()
            .map(|entry| (entry.kind, entry.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (OutputKind::Notice, "Claude Code started with opus."),
                (OutputKind::ToolCall, r#"Bash {"command":"ls"}"#),
                (OutputKind::Error, "The turn ended with an error."),
            ]
        );
    }

    #[test]
    fn tool_call_text_cuts_a_long_input() {
        let input = "é".repeat(TOOL_INPUT_MAX_CHARS + 1);

        let text = tool_call_text("Write", &input);

        assert_eq!(text, format!("Write {}…", "é".repeat(TOOL_INPUT_MAX_CHARS)));
    }

    fn started(id: &str) -> Result<SessionStartResult, StartError> {
        Ok(SessionStartResult {
            session_id: id.to_owned(),
        })
    }

    #[test]
    fn begin_start_refuses_a_second_start_in_progress() {
        let mut state = SessionsState::default();

        let first = state.begin_start();
        let second = state.begin_start();

        assert!(first.is_some());
        assert_eq!(second, None);
        assert!(state.is_starting());
    }

    #[test]
    fn begin_start_clears_the_last_error() {
        let mut state = SessionsState::default();
        state.show_error("gone");

        state.begin_start();

        assert_eq!(state.error, None);
    }

    #[test]
    fn a_started_session_is_listed_first() {
        let mut state = SessionsState::default();
        let first = state.begin_start().unwrap();
        state.apply_start_result(first, params("first"), started("s1"));
        let second = state.begin_start().unwrap();

        state.apply_start_result(second, params("second"), started("s2"));

        let ids: Vec<_> = state
            .sessions
            .iter()
            .map(|session| session.id.as_str())
            .collect();
        assert_eq!(ids, ["s2", "s1"]);
        assert_eq!(state.sessions[0].prompt, "second");
        assert!(!state.is_starting());
    }

    #[test]
    fn a_failed_start_keeps_its_error_and_lists_nothing() {
        let mut state = SessionsState::default();
        let start = state.begin_start().unwrap();

        state.apply_start_result(start, params("first"), Err(StartError::NotConnected));

        assert!(state.sessions.is_empty());
        assert!(!state.is_starting());
        assert_eq!(
            state.error,
            Some(StartError::NotConnected.to_string().into())
        );
    }

    #[test]
    fn mark_slow_keeps_the_start_waiting() {
        let mut state = SessionsState::default();
        let start = state.begin_start().unwrap();

        state.mark_slow(start);

        assert!(state.is_slow());
        assert!(state.is_starting());
        assert_eq!(state.begin_start(), None);
        assert_eq!(state.error, None);
    }

    #[test]
    fn a_slow_start_that_answers_is_listed_and_no_longer_slow() {
        let mut state = SessionsState::default();
        let start = state.begin_start().unwrap();
        state.mark_slow(start);

        state.apply_start_result(start, params("slow"), started("s1"));

        assert_eq!(state.sessions[0].id, "s1");
        assert!(!state.is_slow());
        assert!(!state.is_starting());
    }

    #[test]
    fn the_timer_of_an_earlier_start_does_not_mark_a_later_one() {
        let mut state = SessionsState::default();
        let first = state.begin_start().unwrap();
        state.apply_start_result(first, params("first"), started("s1"));
        let second = state.begin_start().unwrap();

        state.mark_slow(first);

        assert!(!state.is_slow());
        assert!(state.is_starting());
        state.apply_start_result(second, params("second"), started("s2"));
        assert!(!state.is_starting());
    }

    #[test]
    fn project_name_is_the_last_part_of_the_folder() {
        let session = summary(started_result("s1"), params_in("/projects/hexe"));

        assert_eq!(session.project_name(), "hexe");
    }

    #[test]
    fn folder_name_ignores_a_trailing_slash() {
        assert_eq!(folder_name("/projects/hexe/"), "hexe");
    }

    #[test]
    fn project_name_of_the_root_folder_is_its_path() {
        let session = summary(started_result("s1"), params_in("/"));

        assert_eq!(session.project_name(), "/");
    }
}
