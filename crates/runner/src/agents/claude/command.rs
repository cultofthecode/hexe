//! Finding the installed `claude` binary and building the command that starts it the way the
//! Claude Agent SDK does.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

/// The flags both SDKs always pass, plus the one they add for a permission callback.
const CLI_ARGS: [&str; 6] = [
    "--output-format",
    "stream-json",
    "--verbose",
    "--input-format",
    "stream-json",
    "--permission-prompt-tool=stdio",
];

/// The binary name of Claude Code.
const CLI_NAME: &str = "claude";

/// The entrypoint Claude Code reports for Hexe sessions.
const ENTRYPOINT: &str = "hexe";

/// How the app names itself to Claude Code, as the SDK's `client_app` option does.
const CLIENT_APP: &str = concat!("hexe/", env!("CARGO_PKG_VERSION"));

/// Variables a parent Claude session sets. They must not leak into the child, for example when
/// Hexe itself is started from Claude Code.
const HOST_SESSION_VARIABLES: [&str; 17] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE",
    "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
    "AI_AGENT",
];

/// Finds the installed `claude` binary like the Python SDK: first in each absolute `PATH`
/// entry, then in the usual install locations. Only executable files count, as with
/// `shutil.which`. It checks files, so call it from
/// `spawn_blocking`.
///
/// # Errors
///
/// Fails with [`io::ErrorKind::NotFound`] when Claude Code is not installed.
pub(super) fn find_cli() -> io::Result<PathBuf> {
    find_on_path()
        .or_else(find_in_install_locations)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Claude Code not found. Install it with: npm install -g @anthropic-ai/claude-code",
            )
        })
}

/// The command that starts `cli` in `project` with the SDK flags, in its own process group, with
/// stdin and stdout piped and the user's own environment and sign-in.
pub(super) fn claude_command(cli: &Path, project: &Path) -> Command {
    let mut command = Command::new(cli);
    HOST_SESSION_VARIABLES.iter().for_each(|key| {
        command.env_remove(key);
    });
    command
        .args(CLI_ARGS)
        .current_dir(project)
        .env("CLAUDE_CODE_ENTRYPOINT", ENTRYPOINT)
        .env("PWD", project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    set_env_unless_present(&mut command, "CLAUDE_CODE_SDK_READS_SESSION_STATE", "1");
    set_env_unless_present(&mut command, "CLAUDE_AGENT_SDK_CLIENT_APP", CLIENT_APP);
    command
}

/// The first `claude` binary in an absolute `PATH` entry.
fn find_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(CLI_NAME))
        .find(|candidate| is_executable(candidate))
}

/// The first `claude` binary in the install locations the Python SDK checks.
fn find_in_install_locations() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    install_locations(&home)
        .into_iter()
        .find(|candidate| is_executable(candidate))
}

/// The install locations the Python SDK checks on macOS and Linux.
fn install_locations(home: &Path) -> [PathBuf; 6] {
    [
        home.join(".npm-global/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
        home.join(".local/bin/claude"),
        home.join("node_modules/.bin/claude"),
        home.join(".yarn/bin/claude"),
        home.join(".claude/local/claude"),
    ]
}

/// Whether `path` is a file that someone may execute.
fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Sets an environment variable for the child only if the user has not set it.
fn set_env_unless_present(command: &mut Command, key: &str, value: &str) {
    if std::env::var_os(key).is_none() {
        command.env(key, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str, mode: u32) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("hexe-command-test-{}-{name}", std::process::id()));
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[test]
    fn is_executable_accepts_file_with_exec_bit() {
        let path = temp_file("exec", 0o755);

        assert!(is_executable(&path));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn is_executable_rejects_file_without_exec_bit() {
        let path = temp_file("plain", 0o644);

        assert!(!is_executable(&path));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn is_executable_rejects_folder() {
        assert!(!is_executable(&std::env::temp_dir()));
    }
}
