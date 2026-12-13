//! What the sessions slice shows: the started sessions, a start in progress and the last error.

use std::path::Path;

use gpui::SharedString;
use hexe_shared::protocol::sessions::{SessionStartParams, SessionStartResult};

use super::handler::StartError;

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
    /// A start waits for the runner.
    pub is_starting: bool,
    /// Why the last start failed, if it did.
    pub error: Option<SharedString>,
}

impl SessionsState {
    /// Marks a start as in progress and clears the last error. Returns false, and changes
    /// nothing, when a start is already in progress.
    pub fn begin_start(&mut self) -> bool {
        if self.is_starting {
            return false;
        }
        self.is_starting = true;
        self.error = None;
        true
    }

    /// Ends the start in progress: lists the started session, or keeps the error to show it.
    pub fn apply_start_result(
        &mut self,
        params: SessionStartParams,
        result: Result<SessionStartResult, StartError>,
    ) {
        self.is_starting = false;
        match result {
            Ok(started) => self.sessions.insert(0, summary(started, params)),
            Err(error) => self.show_error(error),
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

        assert!(first);
        assert!(!second);
        assert!(state.is_starting);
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
        state.begin_start();
        state.apply_start_result(params("first"), started("s1"));
        state.begin_start();

        state.apply_start_result(params("second"), started("s2"));

        let ids: Vec<_> = state
            .sessions
            .iter()
            .map(|session| session.id.as_str())
            .collect();
        assert_eq!(ids, ["s2", "s1"]);
        assert_eq!(state.sessions[0].prompt, "second");
        assert!(!state.is_starting);
    }

    #[test]
    fn a_failed_start_keeps_its_error_and_lists_nothing() {
        let mut state = SessionsState::default();
        state.begin_start();

        state.apply_start_result(params("first"), Err(StartError::NotConnected));

        assert!(state.sessions.is_empty());
        assert!(!state.is_starting);
        assert_eq!(
            state.error,
            Some(StartError::NotConnected.to_string().into())
        );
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
