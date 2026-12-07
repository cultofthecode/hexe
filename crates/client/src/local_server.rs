use std::io;
use std::path::PathBuf;
use std::time::Duration;

use hexe_shared::DEFAULT_SERVER_ADDRESS;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::sleep;

const STARTUP_ATTEMPTS: u32 = 50;
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// A server process started by the client. It is stopped when this value is dropped.
#[derive(Debug)]
pub struct LocalServer {
    _process: Child,
}

/// Starts the local server unless one is already listening, and waits until it accepts connections.
pub async fn ensure_running() -> io::Result<Option<LocalServer>> {
    if is_listening().await {
        return Ok(None);
    }
    let server = LocalServer { _process: spawn()? };
    wait_until_listening().await?;
    Ok(Some(server))
}

async fn is_listening() -> bool {
    TcpStream::connect(DEFAULT_SERVER_ADDRESS).await.is_ok()
}

fn spawn() -> io::Result<Child> {
    let binary = server_binary()?;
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

/// The `hexe-server` binary is expected next to the client binary.
fn server_binary() -> io::Result<PathBuf> {
    let client = std::env::current_exe()?;
    Ok(client.with_file_name(format!("hexe-server{}", std::env::consts::EXE_SUFFIX)))
}

async fn wait_until_listening() -> io::Result<()> {
    for _ in 0..STARTUP_ATTEMPTS {
        if is_listening().await {
            return Ok(());
        }
        sleep(STARTUP_POLL_INTERVAL).await;
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "local server did not start in time",
    ))
}
