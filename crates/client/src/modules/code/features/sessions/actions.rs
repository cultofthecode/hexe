//! The actions of the sessions slice. The buttons and keys of the new-session form and of the
//! session list dispatch them.

use gpui::Action;

gpui::actions!(
    code_sessions,
    [
        /// Starts a session with the project folder and the first message of the form.
        StartSession,
        /// Opens the system dialog to choose the project folder.
        ChooseProjectFolder,
        /// Shows the new-session form in the main pane.
        ShowNewSessionForm
    ]
);

/// Shows the output of a session in the main pane.
#[derive(Action, Clone, Debug, PartialEq, Eq)]
#[action(namespace = code_sessions, no_json)]
pub struct ShowSession {
    /// The id the runner gave the session.
    pub session_id: String,
}
