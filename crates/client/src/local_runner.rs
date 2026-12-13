use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::time::sleep;

const STARTUP_ATTEMPTS: u32 = 50;
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// A runner process started by the client. It is stopped when this value is dropped.
#[derive(Debug)]
pub struct LocalRunner {
    _process: Child,
}

/// Starts the local runner unless one already listens at `socket`, and waits until it accepts
/// connections.
pub async fn ensure_running(socket: &Path) -> io::Result<Option<LocalRunner>> {
    if connect(socket).await.is_ok() {
        return Ok(None);
    }
    let runner = LocalRunner { _process: spawn()? };
    wait_until_listening(socket).await?;
    Ok(Some(runner))
}

/// Opens a connection to the runner's socket.
pub async fn connect(socket: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(socket).await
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
