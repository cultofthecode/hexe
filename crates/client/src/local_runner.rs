use std::fs::File;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use gpui::App;
use hexe_shared::RUNNER_NAME;
use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::time::sleep;

const STARTUP_ATTEMPTS: u32 = 50;
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);
const GROUP_AND_OTHER_BITS: u32 = 0o077;
const LOG_EXTENSION: &str = "log";

/// How long the app waits at quit for the runner it started to stop its agent sessions and exit,
/// before it kills the runner. Stopping a session takes the runner at most about 11 seconds (5 s
/// for `claude` to exit after its stdin closes, 5 s after SIGTERM, then up to 1 s of reading).
const STOP_GRACE: Duration = Duration::from_secs(15);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// A runner process started by the client. It leads a process group of its own, so the signals
/// a terminal sends on Ctrl-C or hangup reach only the client, which then stops the runner in
/// order. When this value is dropped, the runner gets SIGTERM: it then stops its agent sessions
/// cleanly and exits on its own.
#[derive(Debug)]
pub struct LocalRunner {
    process: Child,
}

impl Drop for LocalRunner {
    fn drop(&mut self) {
        self.signal(Signal::SIGTERM);
    }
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

/// Holds the runner the client started. The app stops it when it quits, also while the client is
/// still waiting for it to listen or for its handshake, and a quit keeps a new one from starting.
#[derive(Debug, Clone, Default)]
pub struct StartedRunner(Arc<Mutex<Slot>>);

/// The state behind a [`StartedRunner`].
#[derive(Debug, Default)]
struct Slot {
    runner: Option<LocalRunner>,
    quitting: bool,
}

impl StartedRunner {
    /// An empty holder whose runner, once started, is stopped when the app quits.
    pub fn stopped_on_quit(cx: &mut App) -> Self {
        let started = Self::default();
        let on_quit = started.clone();
        cx.on_app_quit(move |_| {
            on_quit.stop_for_quit(STOP_GRACE);
            async {}
        })
        .detach();
        started
    }

    /// Starts a runner with `spawn` and keeps it, unless the app is quitting. Both happen under
    /// one lock, so a quit either finds the runner or keeps it from starting.
    fn start(&self, spawn: impl FnOnce() -> io::Result<Child>) -> io::Result<()> {
        let mut slot = self.lock();
        if slot.quitting {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the app is quitting",
            ));
        }
        slot.runner = Some(LocalRunner { process: spawn()? });
        Ok(())
    }

    /// Forgets the kept runner if it has already exited, for example because another runner
    /// took the socket first. This is best-effort: a runner that exits a moment later stays
    /// kept, which is harmless, because stopping it only signals that runner's own processes.
    fn release_if_exited(&self) {
        let mut slot = self.lock();
        if slot.runner.as_mut().is_some_and(LocalRunner::has_exited) {
            slot.runner = None;
        }
    }

    /// Keeps any new runner from starting, then stops the kept runner.
    fn stop_for_quit(&self, grace: Duration) {
        self.lock().quitting = true;
        self.stop(grace);
    }

    /// Stops the kept runner, if any. See [`LocalRunner::stop`]. It holds the lock until the runner
    /// has stopped, so a quit during a stop waits for it instead of finding an empty holder.
    fn stop(&self, grace: Duration) {
        let mut slot = self.lock();
        if let Some(mut runner) = slot.runner.take() {
            runner.stop(grace);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts the local runner unless one already listens at `socket`, keeps it in `started` and
/// waits until it accepts connections. A runner that does not start in time is stopped again.
pub async fn ensure_running(socket: &Path, started: &StartedRunner) -> io::Result<()> {
    match connect(socket).await {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Err(error),
        Err(_) => {}
    }
    started.start(|| spawn(socket))?;
    if let Err(error) = wait_until_listening(socket).await {
        stop_off_the_runtime(started).await;
        return Err(error);
    }
    started.release_if_exited();
    Ok(())
}

/// Stops the kept runner on the blocking pool, so the wait does not hold up the runtime.
async fn stop_off_the_runtime(started: &StartedRunner) {
    let started = started.clone();
    tokio::task::spawn_blocking(move || started.stop(STOP_GRACE))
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
/// to it can be stopped with SIGTTOU.
fn spawn(socket: &Path) -> io::Result<Child> {
    let binary = runner_binary()?;
    let log = File::create(socket.with_extension(LOG_EXTENSION))?;
    Command::new(&binary)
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
        let started = StartedRunner::default();

        ensure_running(&socket, &started).await.unwrap();

        assert!(started.lock().runner.is_none());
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
    async fn start_after_quit_spawns_nothing() {
        let started = StartedRunner::default();
        started.stop_for_quit(Duration::ZERO);

        let result = started.start(|| panic!("a runner was spawned after quit"));

        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[tokio::test]
    async fn release_if_exited_forgets_a_runner_that_already_exited() {
        let started = StartedRunner::default();
        started.start(|| Ok(spawn_group("exit 0"))).unwrap();
        while !started.lock().runner.as_mut().unwrap().has_exited() {
            sleep(Duration::from_millis(10)).await;
        }

        started.release_if_exited();

        assert!(started.lock().runner.is_none());
    }

    #[test]
    fn quit_during_a_stop_waits_for_it() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let started = StartedRunner::default();
        runtime.block_on(async {
            let mut process = spawn_group("trap '' TERM; echo ready; sleep 30");
            first_line(&mut process).await;
            started.start(|| Ok(process)).unwrap();
        });
        let stopping = started.clone();
        let grace = Duration::from_millis(300);
        let stop = std::thread::spawn(move || stopping.stop(grace));
        wait_until_locked(&started);
        let begin = Instant::now();

        started.stop_for_quit(Duration::ZERO);

        assert!(begin.elapsed() >= grace / 2);
        stop.join().unwrap();
    }

    /// Waits until another thread holds the lock of `started`, for at most two seconds.
    fn wait_until_locked(started: &StartedRunner) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while started.0.try_lock().is_ok() && Instant::now() < deadline {
            std::thread::yield_now();
        }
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
