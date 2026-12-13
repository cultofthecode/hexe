pub mod jsonrpc;
pub mod protocol;

/// Name of the application, shared between client and runner.
pub const APP_NAME: &str = "Hexe Code";

/// Name of the process that runs agents.
pub const RUNNER_NAME: &str = "Hexe Runner";

/// Environment variable that names the user's runtime directory on Unix.
///
/// When it is not set, the runner uses the system temporary directory, which macOS keeps private
/// to each user.
pub const RUNTIME_DIR_ENV: &str = "XDG_RUNTIME_DIR";

/// File name of the runner's Unix socket inside the user's runtime directory.
pub const RUNNER_SOCKET_FILE: &str = "hexe-runner.sock";

/// Prefix of the runner's Windows named pipe. The user name follows it, so each user has a pipe.
pub const RUNNER_PIPE_PREFIX: &str = r"\\.\pipe\hexe-runner-";

/// Environment variable that holds the current user name on Windows.
pub const WINDOWS_USER_ENV: &str = "USERNAME";
