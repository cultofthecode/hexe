//! The settings file, `settings.json` in the user's config directory.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};

const SETTINGS_FILE: &str = "settings.json";

/// The saved settings. A setting missing from the file has its default value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Values {
    pub(super) keep_runner_running: bool,
}

/// Saves settings on a thread of its own, one after the other in the order they changed, so the
/// file always ends with the last change. [`Writer::flush`] waits for the saves still queued.
#[derive(Debug)]
pub(super) struct Writer {
    changes: Option<mpsc::Sender<Values>>,
    thread: Option<JoinHandle<bool>>,
    last_saved: bool,
}

impl Writer {
    /// Starts the thread that saves settings to `path`.
    fn start(path: PathBuf) -> Self {
        let (changes, received) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("hexe-settings".into())
            .spawn(move || save_each(&path, received))
            .inspect_err(|error| eprintln!("cannot start saving settings: {error}"))
            .ok();
        Self {
            changes: Some(changes),
            last_saved: thread.is_some(),
            thread,
        }
    }

    /// A writer that saves nothing, for when the settings file cannot be found.
    fn without_file() -> Self {
        Self {
            changes: None,
            thread: None,
            last_saved: false,
        }
    }

    /// Saves `values` in the background.
    pub(super) fn save(&self, values: Values) {
        let sent = self
            .changes
            .as_ref()
            .is_some_and(|changes| changes.send(values).is_ok());
        if !sent {
            eprintln!("cannot save settings: the settings file is not available");
        }
    }

    /// Takes no more changes, waits until every queued change is saved and returns whether the
    /// file holds this app's last change: true when the last save succeeded or nothing changed.
    /// Blocks the calling thread, so the app calls it when it quits.
    pub(super) fn flush(&mut self) -> bool {
        self.changes = None;
        if let Some(thread) = self.thread.take() {
            self.last_saved = thread.join().unwrap_or(false);
        }
        self.last_saved
    }
}

/// Loads the settings, or the defaults when there are none or they cannot be read, and starts
/// the writer that saves them.
pub(super) fn open() -> (Values, Writer) {
    match settings_path() {
        Ok(path) => (load_or_default(&path), Writer::start(path)),
        Err(error) => {
            eprintln!("cannot find the settings file: {error}");
            (Values::default(), Writer::without_file())
        }
    }
}

/// The settings saved in the file now, for example by another app instance, or `fallback` when
/// the file cannot be found or read.
pub(super) fn reload(fallback: Values) -> Values {
    let Ok(path) = settings_path() else {
        return fallback;
    };
    load(&path).unwrap_or_else(|error| {
        eprintln!("cannot read settings from {}: {error}", path.display());
        fallback
    })
}

/// Saves each change received until every sender is dropped, and returns whether the last save
/// succeeded (true when nothing changed).
fn save_each(path: &Path, received: mpsc::Receiver<Values>) -> bool {
    let mut last_saved = true;
    for values in received {
        last_saved = save(path, values)
            .inspect_err(|error| eprintln!("cannot save settings to {}: {error}", path.display()))
            .is_ok();
    }
    last_saved
}

/// The settings at `path`, or the defaults when they cannot be read.
fn load_or_default(path: &Path) -> Values {
    load(path).unwrap_or_else(|error| {
        eprintln!("cannot read settings from {}: {error}", path.display());
        Values::default()
    })
}

/// The settings at `path`, or the defaults when the file does not exist.
fn load(path: &Path) -> io::Result<Values> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Values::default()),
        Err(error) => return Err(error),
    };
    serde_json::from_str(&text).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Writes `values` to `path`, creating its directory. It writes a temporary file first and
/// renames it, so an app that ends during the write leaves the previous file intact.
fn save(path: &Path, values: Values) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = temp_path(path);
    let text = serde_json::to_string_pretty(&values).map_err(io::Error::other)?;
    std::fs::write(&temp, text + "\n")?;
    std::fs::rename(&temp, path)
}

/// A temporary file next to `path` that only this process writes, so two app instances that
/// save at the same time never rename each other's half-written file.
fn temp_path(path: &Path) -> PathBuf {
    path.with_extension(format!("json.{}.tmp", std::process::id()))
}

/// The settings file in the user's config directory.
fn settings_path() -> io::Result<PathBuf> {
    Ok(config_dir()?.join(SETTINGS_FILE))
}

/// Hexe's config directory on macOS: `~/Library/Application Support/Hexe`.
#[cfg(target_os = "macos")]
fn config_dir() -> io::Result<PathBuf> {
    Ok(home_dir()?
        .join("Library/Application Support")
        .join(hexe_shared::APP_NAME))
}

/// Hexe's config directory on Linux: `$XDG_CONFIG_HOME/hexe`, or `~/.config/hexe` when that is
/// not set.
#[cfg(not(target_os = "macos"))]
fn config_dir() -> io::Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home_dir()?.join(".config"),
    };
    Ok(base.join("hexe"))
}

fn home_dir() -> io::Result<PathBuf> {
    std::env::home_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cannot find the home directory"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("hexe-settings-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn load_returns_the_defaults_when_there_is_no_file() {
        let path = temp_dir_path("missing").join(SETTINGS_FILE);

        let values = load(&path).unwrap();

        assert_eq!(values, Values::default());
        assert!(!values.keep_runner_running);
    }

    #[test]
    fn save_creates_the_directory_and_load_reads_the_values_back() {
        let dir = temp_dir_path("saved");
        let path = dir.join("config").join(SETTINGS_FILE);
        let values = Values {
            keep_runner_running: true,
        };

        save(&path, values).unwrap();

        assert_eq!(load(&path).unwrap(), values);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn flush_waits_until_the_last_change_is_saved() {
        let dir = temp_dir_path("flushed");
        let path = dir.join(SETTINGS_FILE);
        let mut writer = Writer::start(path.clone());
        let last = Values {
            keep_runner_running: true,
        };
        writer.save(Values::default());
        writer.save(last);

        let saved = writer.flush();

        assert!(saved);
        assert_eq!(load(&path).unwrap(), last);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn flush_reports_a_last_save_that_failed() {
        let dir = temp_dir_path("unwritable");
        std::fs::create_dir_all(&dir).unwrap();
        let not_a_dir = dir.join("file");
        std::fs::write(&not_a_dir, "").unwrap();
        let mut writer = Writer::start(not_a_dir.join(SETTINGS_FILE));
        writer.save(Values {
            keep_runner_running: true,
        });

        let saved = writer.flush();

        assert!(!saved);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn temp_path_belongs_to_this_process() {
        let path = Path::new("/config/settings.json");

        let temp = temp_path(path);

        assert_eq!(temp.parent(), path.parent());
        assert!(
            temp.to_string_lossy()
                .contains(&std::process::id().to_string())
        );
    }

    #[test]
    fn load_rejects_a_file_that_is_not_settings() {
        let dir = temp_dir_path("broken");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SETTINGS_FILE);
        std::fs::write(&path, "not json").unwrap();

        let error = load(&path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_gives_a_missing_setting_its_default() {
        let dir = temp_dir_path("partial");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SETTINGS_FILE);
        std::fs::write(&path, "{}").unwrap();

        let values = load(&path).unwrap();

        assert_eq!(values, Values::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
