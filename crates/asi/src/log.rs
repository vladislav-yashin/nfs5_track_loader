//! Startup log.
//!
//! The ASI cannot use a console and must never panic while writing, so every
//! failure to open or write the file is ignored: logging degrades to nothing
//! instead of breaking initialization.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Log file name next to the executable.
pub const FILE_NAME: &str = "nfs5_custom_tracks.log";

static GLOBAL: OnceLock<Mutex<Logger>> = OnceLock::new();

/// Installs the process-wide logger used by the hooks.
pub fn install_global(logger: Logger) {
    let _ = GLOBAL.set(Mutex::new(logger));
}

/// Writes a trace line from a hook. Never blocks: a re-entrant call is dropped.
pub fn trace(message: impl AsRef<str>) {
    write(Level::Trace, message.as_ref());
}

/// Writes an info line from a hook.
pub fn info(message: impl AsRef<str>) {
    write(Level::Info, message.as_ref());
}

/// Writes a warning from a hook.
pub fn warn(message: impl AsRef<str>) {
    write(Level::Warn, message.as_ref());
}

/// Writes an error from a hook.
pub fn error(message: impl AsRef<str>) {
    write(Level::Error, message.as_ref());
}

/// `true` when trace output is enabled; callers skip expensive formatting.
#[cfg_attr(not(target_arch = "x86"), allow(dead_code))]
#[must_use]
pub fn trace_enabled() -> bool {
    GLOBAL
        .get()
        .and_then(|lock| lock.try_lock().ok().map(|logger| logger.level == 0))
        .unwrap_or(false)
}

fn write(level: Level, message: &str) {
    let Some(lock) = GLOBAL.get() else {
        return;
    };
    let Ok(mut logger) = lock.try_lock() else {
        return;
    };
    logger.write(level, message);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Trace = 0,
    Info = 1,
    Warn = 2,
    Error = 3,
}

/// Append-only logger with a configurable verbosity.
pub struct Logger {
    path: PathBuf,
    level: u8,
    started: Instant,
}

impl Logger {
    /// Creates a logger that writes next to the executable.
    ///
    /// The previous log is removed so one file always describes one session.
    #[must_use]
    pub fn new(root: &Path, level: u8) -> Self {
        let path = root.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);
        Self {
            path,
            level,
            started: Instant::now(),
        }
    }

    fn write(&mut self, level: Level, message: &str) {
        if self.level > 3 || self.level > level as u8 {
            return;
        }
        let Ok(mut file) = open(&self.path) else {
            return;
        };
        let elapsed = self.started.elapsed().as_secs_f64();
        let name = match level {
            Level::Trace => "TRACE",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        };
        let _ = writeln!(file, "[{elapsed:9.4}] [{name:^5}] {message}");
    }
}

fn open(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}
