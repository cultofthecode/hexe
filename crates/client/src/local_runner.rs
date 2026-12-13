use std::fs::File;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use hexe_shared::protocol::lifetime::{
    LIFETIME_SET_KEEP_RUNNING, SetKeepRunningParams, SetKeepRunningResult,
};
use hexe_shared::{RUNNER_NAME, STOP_WHEN_UNUSED_FLAG};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::time::sleep;

use crate::rpc::{CallError, Connection};

const STARTUP_ATTEMPTS: u32 = 50;
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);
const GROUP_AND_OTHER_BITS: u32 = 0o077;
const LOG_EXTENSION: &str = "log";

/// How long the client waits for a runner that did not start in time to stop its agent sessions
/// and exit, before it kills the runner. Stopping a session takes the runner at most about 11
/// seconds (5 s for `claude` to exit after its stdin closes, 5 s after SIGTERM, then up to 1 s of
/// reading).
const STOP_GRACE: Duration = Duration::from_secs(15);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// A runner process the client started. It leads a process group of its own, so the signals a
/// terminal sends on Ctrl-C or hangup reach only the client. Dropping this value leaves the
/// runner running: once it listens, the runner decides on its own when to stop (see
/// [`set_keep_running`]).
#[derive(Debug)]
struct LocalRunner {
    process: Child,
}

impl LocalRunner {
    /// Sends SIGTERM, waits up to `grace` for the runner to exit, then kills its process group.
    /// Blocks the calling thread. The Claude Code sessions of the runner lead process groups of
    /// their own; if the runner is killed, their stdin closes and they exit on their own.
    fn stop(&mut self, grace: Duration) {
        self.signal(Signal::SIGTERM);
        if !self.exits_within(grace) {
            self.signal(Signal::SIGKILL);
        }
    }

    /// Sends `signal` to the runner's process group, unless the runner has already been reaped.
    fn signal(&self, signal: Signal) {
        let Some(group) = self.process.id().and_then(|id| i32::try_from(id).ok()) else {
            return;
        };
        match killpg(Pid::from_raw(group), signal) {
            Ok(()) | Err(Errno::ESRCH) => {}
            Err(error) => eprintln!("cannot stop {RUNNER_NAME}: {error}"),
        }
    }

    /// Whether the process exits within `grace`. Blocks the calling thread.
    fn exits_within(&mut self, grace: Duration) -> bool {
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if self.has_exited() {
                return true;
            }
            std::thread::sleep(STOP_POLL_INTERVAL);
        }
        self.has_exited()
    }

    /// Whether the process has exited. A process whose state cannot be read counts as running.
    fn has_exited(&mut self) -> bool {
        matches!(self.process.try_wait(), Ok(Some(_)))
    }
}

/// Starts the local runner unless one already listens at `socket`, and waits until it accepts
/// connections. A runner that does not start in time is stopped again. With `keep_running`
/// off, the runner starts with [`STOP_WHEN_UNUSED_FLAG`], so it stops on its own when no client
/// connects, also when the app ends before it connects.
pub async fn ensure_running(socket: &Path, keep_running: bool) -> io::Result<()> {
    match connect(socket).await {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Err(error),
        Err(_) => {}
    }
    let runner = LocalRunner {
        process: spawn(socket, keep_running)?,
    };
    if let Err(error) = wait_until_listening(socket).await {
        stop_off_the_runtime(runner).await;
        return Err(error);
    }
    Ok(())
}

/// Tells the runner behind `connection` whether to keep running when no client is connected.
/// The runner applies it when its last client disconnects, for example when the app closes.
///
/// # Errors
///
/// Fails like [`Connection::call`].
pub async fn set_keep_running(
    connection: &Connection,
    keep_running: bool,
) -> Result<(), CallError> {
    let params = SetKeepRunningParams { keep_running };
    let _: SetKeepRunningResult = connection.call(LIFETIME_SET_KEEP_RUNNING, params).await?;
    Ok(())
}

/// The process id of the runner at the other end of `stream`, when the system tells it.
pub fn peer_pid(stream: &UnixStream) -> Option<i32> {
    stream.peer_cred().ok()?.pid()
}

/// Stops a runner that is from another version of Hexe, given its process id from
/// [`peer_pid`], and waits until it has exited: SIGTERM, then SIGKILL after [`STOP_GRACE`]. The
/// runner may not have been started by this client, so only that process gets the signals. Call
/// it while the connection to the runner is still open, so the id cannot belong to another
/// process yet.
///
/// # Errors
///
/// Fails when the process id is unknown, or the process cannot be signalled.
pub async fn stop_outdated(pid: Option<i32>) -> io::Result<()> {
    let pid = pid
        .map(Pid::from_raw)
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "its process id is unknown"))?;
    send(pid, Signal::SIGTERM)?;
    if !process_exits_within(pid, STOP_GRACE).await {
        send(pid, Signal::SIGKILL)?;
    }
    Ok(())
}

/// Sends `signal` to the process `pid`. A process that is already gone counts as success.
fn send(pid: Pid, signal: Signal) -> io::Result<()> {
    match kill(pid, signal) {
        Ok(()) | Err(Errno::ESRCH) => Ok(()),
        Err(error) => Err(io::Error::from(error)),
    }
}

/// Whether the process `pid` is gone within `grace`.
async fn process_exits_within(pid: Pid, grace: Duration) -> bool {
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        if kill(pid, None) == Err(Errno::ESRCH) {
            return true;
        }
        sleep(STOP_POLL_INTERVAL).await;
    }
    false
}

/// Stops `runner` on the blocking pool, so the wait does not hold up the runtime.
async fn stop_off_the_runtime(mut runner: LocalRunner) {
    tokio::task::spawn_blocking(move || runner.stop(STOP_GRACE))
        .await
        .ok();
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

/// Starts the runner as the leader of a new process group. Its output goes to a log file next to
/// `socket`, not to the terminal: a process outside the terminal's foreground group that writes
/// to it can be stopped with SIGTTOU. Without `kill_on_drop`, the runner outlives the client.
fn spawn(socket: &Path, keep_running: bool) -> io::Result<Child> {
    let binary = runner_binary()?;
    let log = File::create(socket.with_extension(LOG_EXTENSION))?;
    Command::new(&binary)
        .args(runner_args(keep_running))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot start {}: {error}", binary.display()),
            )
        })
}

/// The runner's arguments: [`STOP_WHEN_UNUSED_FLAG`] unless it keeps running.
fn runner_args(keep_running: bool) -> &'static [&'static str] {
    if keep_running {
        &[]
    } else {
        &[STOP_WHEN_UNUSED_FLAG]
    }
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
    use std::os::unix::process::ExitStatusExt;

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

        let result = ensure_running(&socket, false).await;

        assert!(result.is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Starts `script` with `sh` as the leader of a new process group, like the runner.
    fn spawn_group(script: &str) -> Child {
        Command::new("sh")
            .args(["-c", script])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Reads the first line the process prints.
    async fn first_line(process: &mut Child) -> String {
        use tokio::io::AsyncBufReadExt;
        let stdout = process.stdout.take().unwrap();
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        lines.next_line().await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn stop_sends_sigterm_first() {
        let mut runner = LocalRunner {
            process: spawn_group("exec sleep 30"),
        };

        runner.stop(Duration::from_secs(5));

        let status = runner.process.wait().await.unwrap();
        assert_eq!(status.signal(), Some(Signal::SIGTERM as i32));
    }

    #[tokio::test]
    async fn stop_kills_the_process_group_of_a_runner_that_ignores_sigterm() {
        let mut process = spawn_group("trap '' TERM; sleep 30 & echo $!; wait");
        let child = Pid::from_raw(first_line(&mut process).await.parse().unwrap());
        let mut runner = LocalRunner { process };

        runner.stop(Duration::from_millis(200));

        let status = runner.process.wait().await.unwrap();
        assert_eq!(status.signal(), Some(Signal::SIGKILL as i32));
        assert!(eventually_gone(child).await);
    }

    #[tokio::test]
    async fn stop_outdated_sends_sigterm_and_waits_for_the_exit() {
        let mut process = spawn_group("exec sleep 30");
        let pid = process.id().and_then(|id| i32::try_from(id).ok());
        let waiting = tokio::spawn(async move { process.wait().await.unwrap() });

        stop_outdated(pid).await.unwrap();

        let status = waiting.await.unwrap();
        assert_eq!(status.signal(), Some(Signal::SIGTERM as i32));
    }

    #[tokio::test]
    async fn stop_outdated_fails_without_a_process_id() {
        let error = stop_outdated(None).await.unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn runner_that_keeps_running_starts_without_arguments() {
        assert!(runner_args(true).is_empty());
    }

    #[test]
    fn runner_that_does_not_keep_running_stops_when_unused() {
        assert_eq!(runner_args(false), [STOP_WHEN_UNUSED_FLAG]);
    }

    /// Whether the process `pid` is gone within two seconds.
    async fn eventually_gone(pid: Pid) -> bool {
        for _ in 0..100 {
            if nix::sys::signal::kill(pid, None) == Err(Errno::ESRCH) {
                return true;
            }
            sleep(Duration::from_millis(20)).await;
        }
        false
    }
}
