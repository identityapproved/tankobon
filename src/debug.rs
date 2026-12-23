//! `--debug` log for development: a file, because the TUI owns the terminal.
//! Off by default; `debug!` then costs one atomic load.

use std::fmt::Arguments;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

struct Log {
    file: Mutex<File>,
    start: Instant,
}

static LOG: OnceLock<Log> = OnceLock::new();

impl Log {
    /// Start a fresh log at `path`, creating its directory.
    fn create(path: &Path) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(Self {
            file: Mutex::new(File::create(path)?),
            start: Instant::now(),
        })
    }

    /// Append one line, stamped with milliseconds since the start. Unbuffered,
    /// so the last lines survive a crash.
    fn line(&self, args: Arguments) {
        let ms = self.start.elapsed().as_millis();
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = writeln!(file, "{ms:>8} {args}");
    }
}

/// Turn logging on for the rest of the run, writing to `path`.
pub fn init(path: &Path) -> io::Result<()> {
    let _ = LOG.set(Log::create(path)?);
    Ok(())
}

pub fn enabled() -> bool {
    LOG.get().is_some()
}

/// Write a line when logging is on; use through `debug!`.
pub fn write(args: Arguments) {
    if let Some(log) = LOG.get() {
        log.line(args);
    }
}

/// Log a formatted line under `--debug`; arguments are not evaluated without
/// it.
#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => {
        if $crate::debug::enabled() {
            $crate::debug::write(format_args!($($arg)*));
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_stamped_lines_and_is_off_by_default() {
        assert!(!enabled());
        crate::debug!("dropped {}", unreachable_when_off());

        let dir = std::env::temp_dir().join(format!("tankobon-debug-{}", std::process::id()));
        let path = dir.join("sub/debug.log");
        let log = Log::create(&path).unwrap();
        log.line(format_args!("decode {}", 7));
        log.line(format_args!("render"));
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().map(|l| l[9..].to_string()).collect();
        assert_eq!(lines, ["decode 7", "render"]);
        let _ = fs::remove_dir_all(&dir);
    }

    fn unreachable_when_off() -> &'static str {
        panic!("arguments must not be evaluated while logging is off")
    }
}
