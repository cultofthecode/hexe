//! The actions of the sessions slice. The buttons of the new-session form dispatch them.

gpui::actions!(
    code_sessions,
    [
        /// Starts a session with the project folder and the first message of the form.
        StartSession,
        /// Opens the system dialog to choose the project folder.
        ChooseProjectFolder
    ]
);
