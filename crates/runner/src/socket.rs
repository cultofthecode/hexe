//! Where the runner's local socket lives and how it is opened, so that only the current user can
//! connect.

use std::io;
use std::path::{Path, PathBuf};

use interprocess::local_socket::tokio::Listener;
use interprocess::local_socket::{GenericFilePath, ListenerOptions, ToFsName};

/// Returns the path of the runner's local socket for the current user.
///
/// On Unix this is [`RUNNER_SOCKET_FILE`](hexe_shared::RUNNER_SOCKET_FILE) in the user's runtime
/// directory. On Windows it is a named pipe that carries the user name.
///
/// # Errors
///
/// On Unix, fails when the runtime directory is missing or other users can open it. On Windows,
/// fails when the user name is not set.
pub fn default_path() -> io::Result<PathBuf> {
    platform::default_path()
}

/// Opens the local socket at `path`. Only the current user can connect to it.
///
/// On Unix, a socket file left behind by a runner that no longer runs is removed first.
///
/// # Errors
///
/// Fails when a runner already listens at `path` ([`io::ErrorKind::AddrInUse`] on Unix, the
/// operating system's error on Windows), or when the socket cannot be created.
pub fn bind(path: &Path) -> io::Result<Listener> {
    platform::remove_stale_socket(path)?;
    let options = ListenerOptions::new().name(path.to_fs_name::<GenericFilePath>()?);
    let listener = platform::restrict_to_owner(options)?.create_tokio()?;
    platform::restrict_file_to_owner(path)?;
    Ok(listener)
}

#[cfg(unix)]
mod platform {
    use std::io;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};

    use hexe_shared::{RUNNER_SOCKET_FILE, RUNTIME_DIR_ENV};
    use interprocess::local_socket::ListenerOptions;

    const OWNER_ONLY: u32 = 0o600;
    const GROUP_AND_OTHER_BITS: u32 = 0o077;

    /// The socket file in the user's runtime directory, which must be private.
    pub(super) fn default_path() -> io::Result<PathBuf> {
        let dir = runtime_dir();
        ensure_private(&dir)?;
        Ok(dir.join(RUNNER_SOCKET_FILE))
    }

    /// `$XDG_RUNTIME_DIR` if it is set, otherwise the system temporary directory.
    fn runtime_dir() -> PathBuf {
        std::env::var_os(RUNTIME_DIR_ENV)
            .filter(|dir| !dir.is_empty())
            .map_or_else(std::env::temp_dir, PathBuf::from)
    }

    /// Fails unless only the owner can open `dir`, so no other user can reach or replace the socket.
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
    pub(super) fn remove_stale_socket(path: &Path) -> io::Result<()> {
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

    /// Unix sockets get their access rights from the socket file instead.
    pub(super) fn restrict_to_owner(
        options: ListenerOptions<'_>,
    ) -> io::Result<ListenerOptions<'_>> {
        Ok(options)
    }

    /// Sets the socket file to `0600`. The private runtime directory keeps others out until then.
    pub(super) fn restrict_file_to_owner(path: &Path) -> io::Result<()> {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(OWNER_ONLY))
    }
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::path::{Path, PathBuf};

    use hexe_shared::{RUNNER_PIPE_PREFIX, WINDOWS_USER_ENV};
    use interprocess::local_socket::ListenerOptions;
    use interprocess::os::windows::local_socket::ListenerOptionsExt;
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    use widestring::u16cstr;

    /// A protected DACL with one entry: full access for the pipe's owner, nobody else.
    const OWNER_ONLY_SDDL: &widestring::U16CStr = u16cstr!("D:P(A;;GA;;;OW)");

    /// The named pipe that carries the current user's name.
    pub(super) fn default_path() -> io::Result<PathBuf> {
        let user = std::env::var(WINDOWS_USER_ENV).map_err(|error| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{WINDOWS_USER_ENV}: {error}"),
            )
        })?;
        Ok(PathBuf::from(format!("{RUNNER_PIPE_PREFIX}{user}")))
    }

    /// Named pipes disappear with their process, so nothing is left behind.
    pub(super) fn remove_stale_socket(_path: &Path) -> io::Result<()> {
        Ok(())
    }

    /// Gives the pipe a DACL that only its owner can open.
    pub(super) fn restrict_to_owner(
        options: ListenerOptions<'_>,
    ) -> io::Result<ListenerOptions<'_>> {
        Ok(options.security_descriptor(SecurityDescriptor::deserialize(OWNER_ONLY_SDDL)?))
    }

    /// Named pipes have no file; the DACL already restricts access.
    pub(super) fn restrict_file_to_owner(_path: &Path) -> io::Result<()> {
        Ok(())
    }
}
