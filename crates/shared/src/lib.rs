pub mod jsonrpc;
pub mod protocol;

/// Name of the application, shared between client and runner.
pub const APP_NAME: &str = "Hexe";

/// Name of the process that runs agents.
pub const RUNNER_NAME: &str = "Hexe Runner";

/// Environment variable that names the user's runtime directory.
///
/// When it is not set, the runner uses [`HEXE_HOME_DIR`] in the user's home directory.
pub const RUNTIME_DIR_ENV: &str = "XDG_RUNTIME_DIR";

/// Hexe's directory inside the user's home directory, `~/.hexe`.
pub const HEXE_HOME_DIR: &str = ".hexe";

/// File name of the runner's Unix socket inside the user's runtime directory.
pub const RUNNER_SOCKET_FILE: &str = "hexe-runner.sock";

/// Command-line flag that starts the runner with `keepRunning` off: it stops on its own once no
/// client has been connected for a few seconds. See [`protocol::lifetime`].
pub const STOP_WHEN_UNUSED_FLAG: &str = "--stop-when-unused";
