//! What the sessions slice shows: the started sessions, a start in progress and the last error.

use std::path::Path;
use std::time::Duration;

use gpui::SharedString;
use hexe_shared::RUNNER_NAME;
use hexe_shared::protocol::sessions::{SessionStartParams, SessionStartResult};

use super::handler::StartError;

/// How long a start holds the Start button. After that the button works again, and the start
/// still lists its session if the runner answers later.
pub const START_PATIENCE: Duration = Duration::from_secs(30);

/// Identifies one start, so a late answer ends only the start it belongs to.
pub type StartId = u64;

/// A session the runner started, as the sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    /// The id the runner gave the session.
    pub id: String,
    /// The project folder the agent works in.
    pub project_path: String,
    /// The first message the agent received.
    pub prompt: String,
}

impl SessionSummary {
    /// The name of the project folder, or its whole path when it has no name.
    pub fn project_name(&self) -> &str {
        Path::new(&self.project_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&self.project_path)
    }
}

/// The state of the sessions slice, shared by the new-session form and the session list.
#[derive(Debug, Default)]
pub struct SessionsState {
    /// The started sessions, newest first.
    pub sessions: Vec<SessionSummary>,
    /// Why the last start failed, if it did.
    pub error: Option<SharedString>,
    /// The start that holds the Start button, if one does.
    waiting_for: Option<StartId>,
    /// The id of the latest start.
    last_start: StartId,
}

impl SessionsState {
    /// Whether a start holds the Start button.
    pub fn is_starting(&self) -> bool {
        self.waiting_for.is_some()
    }

    /// Begins a start that holds the Start button, and clears the last error. Returns `None`,
    /// and changes nothing, while another start holds the button.
    pub fn begin_start(&mut self) -> Option<StartId> {
        if self.is_starting() {
            return None;
        }
        self.last_start += 1;
        self.waiting_for = Some(self.last_start);
        self.error = None;
        Some(self.last_start)
    }

    /// Frees the Start button from `start` after [`START_PATIENCE`], and says that its session
    /// shows once the runner answers. Does nothing when `start` has already ended.
    pub fn stop_waiting(&mut self, start: StartId) {
        if self.waiting_for != Some(start) {
            return;
        }
        self.waiting_for = None;
        self.show_error(format!(
            "{RUNNER_NAME} has not answered for {} seconds. If the session starts, it shows in the sidebar.",
            START_PATIENCE.as_secs()
        ));
    }

    /// Ends `start`: lists the started session, or keeps the error to show it. A late answer
    /// is listed too.
    pub fn apply_start_result(
        &mut self,
        start: StartId,
        params: SessionStartParams,
        result: Result<SessionStartResult, StartError>,
    ) {
        if self.waiting_for == Some(start) {
            self.waiting_for = None;
        }
        match result {
            Ok(started) => self.list_started(summary(started, params)),
            Err(error) => self.show_error(error),
        }
    }

    /// Lists `session` first. Clears the notice of a late start when no start holds the button.
    fn list_started(&mut self, session: SessionSummary) {
        self.sessions.insert(0, session);
        if !self.is_starting() {
            self.error = None;
        }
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
    }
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
    fn stop_waiting_frees_the_button_and_says_so() {
        let mut state = SessionsState::default();
        let start = state.begin_start().unwrap();

        state.stop_waiting(start);

        assert!(!state.is_starting());
        assert!(state.error.is_some());
    }

    #[test]
    fn stop_waiting_after_the_answer_changes_nothing() {
        let mut state = SessionsState::default();
        let start = state.begin_start().unwrap();
        state.apply_start_result(start, params("first"), started("s1"));

        state.stop_waiting(start);

        assert_eq!(state.error, None);
    }

    #[test]
    fn a_late_answer_is_listed_and_does_not_end_the_next_start() {
        let mut state = SessionsState::default();
        let slow = state.begin_start().unwrap();
        state.stop_waiting(slow);
        let next = state.begin_start().unwrap();

        state.apply_start_result(slow, params("slow"), started("s1"));

        assert_eq!(state.sessions[0].id, "s1");
        assert!(state.is_starting());
        state.apply_start_result(next, params("next"), started("s2"));
        assert!(!state.is_starting());
    }

    #[test]
    fn a_late_answer_clears_the_waiting_notice() {
        let mut state = SessionsState::default();
        let slow = state.begin_start().unwrap();
        state.stop_waiting(slow);

        state.apply_start_result(slow, params("slow"), started("s1"));

        assert_eq!(state.error, None);
        assert_eq!(state.sessions.len(), 1);
    }

    #[test]
    fn project_name_is_the_last_part_of_the_folder() {
        let session = SessionSummary {
            id: "s1".to_owned(),
            project_path: "/projects/hexe".to_owned(),
            prompt: "hi".to_owned(),
        };

        assert_eq!(session.project_name(), "hexe");
    }

    #[test]
    fn project_name_of_the_root_folder_is_its_path() {
        let session = SessionSummary {
            id: "s1".to_owned(),
            project_path: "/".to_owned(),
            prompt: "hi".to_owned(),
        };

        assert_eq!(session.project_name(), "/");
    }
}
