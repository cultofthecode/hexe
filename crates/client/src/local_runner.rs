use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::App;
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::time::sleep;

const STARTUP_ATTEMPTS: u32 = 50;
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);
const GROUP_AND_OTHER_BITS: u32 = 0o077;

/// A runner process started by the client. It is stopped when this value is dropped.
#[derive(Debug)]
pub struct LocalRunner {
    process: Child,
}

impl LocalRunner {
    /// Stops the runner process.
    fn stop(&mut self) -> io::Result<()> {
        self.process.start_kill()
    }
}

/// Stops `runner` when the app quits, so the app leaves no runner behind that it started.
pub fn stop_on_quit(runner: LocalRunner, cx: &mut App) {
    let mut runner = Some(runner);
    cx.on_app_quit(move |_| {
        let stopped = runner.take().map(|mut runner| runner.stop());
        async move {
            if let Some(Err(error)) = stopped {
                eprintln!("cannot stop {}: {error}", hexe_shared::RUNNER_NAME);
            }
        }
    })
    .detach();
}

/// Starts the local runner unless one already listens at `socket`, and waits until it accepts
/// connections.
pub async fn ensure_running(socket: &Path) -> io::Result<Option<LocalRunner>> {
    match connect(socket).await {
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Err(error),
        Err(_) => {}
    }
    let runner = LocalRunner { process: spawn()? };
    wait_until_listening(socket).await?;
    Ok(Some(runner))
}

/// Opens a connection to the runner's socket, but only when the socket's directory is private to
/// the current user, so no other user can have put the socket there.
pub async fn connect(socket: &Path) -> io::Result<UnixStream> {
    ensure_private_dir(socket)?;
    UnixStream::connect(socket).await
}

/// Fails unless only the owner can open the directory that holds `socket`. A private directory
/// that belongs to another user cannot be entered, so this also rules out other owners.
fn ensure_private_dir(socket: &Path) -> io::Result<()> {
    let Some(dir) = socket.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has no parent directory", socket.display()),
        ));
    };
    let mode = std::fs::metadata(dir)?.permissions().mode();
    if mode & GROUP_AND_OTHER_BITS == 0 {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{0} can be opened by other users; make it private with `chmod 700 {0}`",
            dir.display()
        ),
    ))
}

/// The runner's socket for the current user: in `$XDG_RUNTIME_DIR`, or in `~/.hexe` when that is
/// not set.
pub fn socket_path() -> io::Result<PathBuf> {
    let dir = match std::env::var_os(hexe_shared::RUNTIME_DIR_ENV).filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => std::env::home_dir()
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "cannot find the home directory")
            })?
            .join(hexe_shared::HEXE_HOME_DIR),
    };
    Ok(dir.join(hexe_shared::RUNNER_SOCKET_FILE))
}

fn spawn() -> io::Result<Child> {
    let binary = runner_binary()?;
    Command::new(&binary)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot start {}: {error}", binary.display()),
            )
        })
}

/// The `hexe-runner` binary is expected next to the client binary.
fn runner_binary() -> io::Result<PathBuf> {
    let client = std::env::current_exe()?;
    Ok(client.with_file_name("hexe-runner"))
}

async fn wait_until_listening(socket: &Path) -> io::Result<()> {
    for _ in 0..STARTUP_ATTEMPTS {
        if connect(socket).await.is_ok() {
            return Ok(());
        }
        sleep(STARTUP_POLL_INTERVAL).await;
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "local runner did not start in time",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hexe-client-test-{}-{name}", std::process::id()))
    }

    #[tokio::test]
    async fn connect_refuses_socket_in_dir_other_users_can_open() {
        let dir = temp_dir_path("shared");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let socket = dir.join(hexe_shared::RUNNER_SOCKET_FILE);
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();

        let error = connect(&socket).await.unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn ensure_running_leaves_a_listening_runner_alone() {
        let dir = temp_dir_path("running");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join(hexe_shared::RUNNER_SOCKET_FILE);
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();

        let started = ensure_running(&socket).await.unwrap();

        assert!(started.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn stop_ends_the_runner_process() {
        let process = Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut runner = LocalRunner { process };

        runner.stop().unwrap();

        let status = runner.process.wait().await.unwrap();
        assert!(!status.success());
    }
}
