use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::traits::tokio::Stream as _;
use interprocess::local_socket::{GenericFilePath, ToFsName};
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

/// Opens a connection to the runner's local socket.
pub async fn connect(socket: &Path) -> io::Result<Stream> {
    Stream::connect(socket.to_fs_name::<GenericFilePath>()?).await
}

/// The runner's socket for the current user, by the rules in [`hexe_shared`].
#[cfg(unix)]
pub fn socket_path() -> io::Result<PathBuf> {
    let dir = std::env::var_os(hexe_shared::RUNTIME_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from);
    Ok(dir.join(hexe_shared::RUNNER_SOCKET_FILE))
}

/// The runner's named pipe for the current user, by the rules in [`hexe_shared`].
#[cfg(windows)]
pub fn socket_path() -> io::Result<PathBuf> {
    let user = std::env::var(hexe_shared::WINDOWS_USER_ENV).map_err(|error| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{}: {error}", hexe_shared::WINDOWS_USER_ENV),
        )
    })?;
    Ok(PathBuf::from(format!(
        "{}{user}",
        hexe_shared::RUNNER_PIPE_PREFIX
    )))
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
    Ok(client.with_file_name(format!("hexe-runner{}", std::env::consts::EXE_SUFFIX)))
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
