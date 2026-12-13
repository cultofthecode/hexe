//! Where the runner's Unix socket lives and how it is opened, so that only the current user can
//! connect.

use std::io;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use hexe_shared::{RUNNER_SOCKET_FILE, RUNTIME_DIR_ENV};
use tokio::net::UnixListener;

const OWNER_ONLY: u32 = 0o600;
const GROUP_AND_OTHER_BITS: u32 = 0o077;

/// Returns the path of the runner's socket for the current user: [`RUNNER_SOCKET_FILE`] in
/// `$XDG_RUNTIME_DIR`, or in the system temporary directory when that is not set.
///
/// # Errors
///
/// Fails when the directory is missing or other users can open it.
pub fn default_path() -> io::Result<PathBuf> {
    let dir = runtime_dir();
    ensure_private(&dir)?;
    Ok(dir.join(RUNNER_SOCKET_FILE))
}

/// Opens the Unix socket at `path` with permissions `0600`. A socket file left behind by a
/// runner that no longer runs is removed first.
///
/// # Errors
///
/// Fails with [`io::ErrorKind::AddrInUse`] when a runner already listens at `path`, with
/// [`io::ErrorKind::AlreadyExists`] when `path` is not a socket, or when the socket cannot be
/// created.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    remove_stale_socket(path)?;
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(OWNER_ONLY))?;
    Ok(listener)
}

/// `$XDG_RUNTIME_DIR` if it is set, otherwise the system temporary directory.
fn runtime_dir() -> PathBuf {
    std::env::var_os(RUNTIME_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Fails unless only the owner can open `dir`. This keeps other users from taking the socket
/// name or connecting before the socket is set to `0600`.
fn ensure_private(dir: &Path) -> io::Result<()> {
    let mode = std::fs::metadata(dir)?.permissions().mode();
    if mode & GROUP_AND_OTHER_BITS == 0 {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{} can be opened by other users; set {RUNTIME_DIR_ENV} to a private directory",
            dir.display()
        ),
    ))
}

/// Removes a socket file that no runner listens on. Leaves a live runner's socket alone.
fn remove_stale_socket(path: &Path) -> io::Result<()> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !metadata.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists and is not a socket", path.display()),
        ));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("a runner already listens on {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
            std::fs::remove_file(path)
        }
        Err(error) => Err(error),
    }
}
