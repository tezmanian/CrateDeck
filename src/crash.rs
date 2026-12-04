//! Crash handling.
//!
//! A panic hook writes the cause and a backtrace into `cratedeck.log`. A
//! panic on the main thread ends the program, so it also leaves a marker
//! file; on the next start the log of the crashed run is kept as
//! `cratedeck-crash.log` (the new run starts a fresh log) and the interface
//! shows a notice with that path. Panics on other threads (a loader, the
//! audio driver) are logged but do not count as a crash of the program.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::config;

/// Marker file name (in the data folder).
const MARKER: &str = "last-crash.txt";
/// Name under which the log of a crashed run is kept.
pub const CRASH_LOG: &str = "cratedeck-crash.log";

/// What the next start shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CrashNotice {
    /// First line of the panic message.
    pub message: String,
    /// Log file with cause and backtrace.
    pub log: PathBuf,
}

static NOTICE: OnceLock<Option<CrashNotice>> = OnceLock::new();
/// Screenshot/demo runs never leave a crash marker for the real app.
static MARKER_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Switch the crash marker off (demo and screenshot runs).
pub fn disable_marker() {
    MARKER_ENABLED.store(false, std::sync::atomic::Ordering::Relaxed);
}

fn log_name() -> String {
    format!("{}.log", config::APP_ID)
}

/// Record a panic: append to the log, and on the main thread leave the
/// crash marker.
pub fn record_in(dir: &Path, thread: &str, text: &str) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(log_name()))
    {
        let _ = writeln!(f, "\n==== PANIC (thread '{thread}') ====\n{text}");
    }
    if thread == "main" {
        let first = text.lines().next().unwrap_or("").to_string();
        let _ = std::fs::write(dir.join(MARKER), first);
    }
}

/// At start, before logging begins: if the last run crashed, keep its log
/// as `cratedeck-crash.log`, remove the marker and return the notice.
pub fn take_previous_in(dir: &Path) -> Option<CrashNotice> {
    let marker = dir.join(MARKER);
    let message = std::fs::read_to_string(&marker).ok()?;
    let _ = std::fs::remove_file(&marker);
    let crash_log = dir.join(CRASH_LOG);
    let _ = std::fs::remove_file(&crash_log);
    let log = if std::fs::rename(dir.join(log_name()), &crash_log).is_ok() {
        crash_log
    } else {
        dir.join(log_name())
    };
    Some(CrashNotice {
        message: message.trim().to_string(),
        log,
    })
}

/// Install the panic hook (keeps the default hook's output on stderr).
pub fn install_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        let text = format!("{info}\n\nBacktrace:\n{bt}");
        tracing::error!("Absturz im Thread '{thread}': {info}");
        let marker_thread = if MARKER_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
            thread.as_str()
        } else {
            "demo"
        };
        record_in(&config::data_dir(), marker_thread, &text);
        previous(info);
    }));
}

/// Check for a crash of the last run (call once, before logging starts).
pub fn check_previous_run() {
    let _ = NOTICE.set(take_previous_in(&config::data_dir()));
}

/// The notice for the interface (taken once).
pub fn notice() -> Option<CrashNotice> {
    NOTICE.get().cloned().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_main_thread_panic_is_reported_on_the_next_start() {
        let dir = std::env::temp_dir().join(format!("cratedeck_crash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(log_name()), "INFO started\n").unwrap();
        // A worker thread panic is logged but is no crash.
        record_in(&dir, "cratedeck-loader", "panicked at x.rs:1\nbacktrace");
        assert!(take_previous_in(&dir).is_none());
        // The main thread panics.
        record_in(
            &dir,
            "main",
            "panicked at src/app.rs:10:5:\nboom\n\nBacktrace:\n…",
        );
        let n = take_previous_in(&dir).expect("notice");
        assert_eq!(n.message, "panicked at src/app.rs:10:5:");
        assert_eq!(n.log, dir.join(CRASH_LOG));
        let kept = std::fs::read_to_string(&n.log).unwrap();
        assert!(
            kept.contains("INFO started") && kept.contains("Backtrace") && kept.contains("boom")
        );
        // Only once.
        assert!(take_previous_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
