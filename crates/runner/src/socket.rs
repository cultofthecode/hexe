//! Where the runner's Unix socket lives and how it is opened, so that only the current user can
//! connect.

use std::fs::{File, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hexe_shared::{HEXE_HOME_DIR, RUNNER_SOCKET_FILE, RUNTIME_DIR_ENV};
use tokio::net::UnixListener;

const OWNER_ONLY: u32 = 0o600;
const OWNER_ONLY_DIR: u32 = 0o700;
const GROUP_AND_OTHER_BITS: u32 = 0o077;
const LOCK_EXTENSION: &str = "lock";

/// The runner's listening socket. It holds the lock that keeps other runners off the same path
/// for as long as it lives.
#[derive(Debug)]
pub struct Listener {
    pub(crate) socket: UnixListener,
    _lock: File,
}

/// Returns the path of the runner's socket for the current user: [`RUNNER_SOCKET_FILE`] in
/// `$XDG_RUNTIME_DIR`, or in `~/.hexe` when that is not set. Creates `~/.hexe` with
/// permissions `0700` if it does not exist.
///
/// # Errors
///
/// Fails when the home directory is unknown, the directory cannot be created, or other users can
/// open it.
pub fn default_path() -> io::Result<PathBuf> {
    let dir = runtime_dir()?;
    prepare_private_dir(&dir)?;
    Ok(dir.join(RUNNER_SOCKET_FILE))
}

/// Takes the runner lock next to `path`, then opens the Unix socket at `path` with permissions
/// `0600`. A socket file left behind by a runner that no longer runs is removed first.
///
/// # Errors
///
/// Fails with [`io::ErrorKind::AddrInUse`] when another runner holds the lock, with
/// [`io::ErrorKind::AlreadyExists`] when `path` is not a socket, or when the lock or the socket
/// cannot be created.
pub fn bind(path: &Path) -> io::Result<Listener> {
    let lock = lock_runner(path)?;
    remove_stale_socket(path)?;
    let socket = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(OWNER_ONLY))?;
    Ok(Listener {
        socket,
        _lock: lock,
    })
}

/// Takes an exclusive lock on the lock file next to `path`. The lock is released when the
/// returned file is closed, also when the runner is killed.
fn lock_runner(path: &Path) -> io::Result<File> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension(LOCK_EXTENSION))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("a runner already listens on {}", path.display()),
        )),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// `$XDG_RUNTIME_DIR` if it is set, otherwise `~/.hexe`.
fn runtime_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os(RUNTIME_DIR_ENV).filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::home_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cannot find the home directory"))?;
    Ok(home.join(HEXE_HOME_DIR))
}

/// Creates `dir` with permissions `0700` if it is missing, then checks that it is private.
fn prepare_private_dir(dir: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(OWNER_ONLY_DIR).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    ensure_private(dir)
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
            "{0} can be opened by other users; make it private with `chmod 700 {0}`",
            dir.display()
        ),
    ))
}

/// Removes the socket file a previous runner left behind. Only called while holding the runner
/// lock, so no live runner uses it.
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
    std::fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hexe-socket-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn prepare_private_dir_creates_missing_dir_for_owner_only() {
        let dir = temp_dir_path("missing");

        prepare_private_dir(&dir).unwrap();

        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, OWNER_ONLY_DIR);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn prepare_private_dir_refuses_dir_other_users_can_open() {
        let dir = temp_dir_path("shared");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        let error = prepare_private_dir(&dir).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        std::fs::remove_dir(&dir).unwrap();
    }
}
