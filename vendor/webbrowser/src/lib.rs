//! Minimal replacement for the `webbrowser` crate.
//!
//! egui only needs `webbrowser::open(url)` to open hyperlinks. The upstream
//! crate links `shlwapi` on Windows, which is missing from Rust's
//! self-contained MinGW toolchain; this shim uses `ShellExecuteW` (shell32)
//! on Windows, `open` on macOS and `xdg-open` elsewhere.

use std::io::{Error, ErrorKind, Result};

/// Open a URL with the system's default handler.
pub fn open(url: &str) -> Result<()> {
    if url.is_empty() {
        return Err(Error::new(ErrorKind::InvalidInput, "empty URL"));
    }
    imp::open(url)
}

#[cfg(windows)]
mod imp {
    use std::io::{Error, Result};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            op: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub fn open(url: &str) -> Result<()> {
        let op = wide("open");
        let file = wide(url);
        // SAFETY: all pointers are valid, NUL-terminated UTF-16 strings that
        // outlive the call; null is allowed for hwnd/params/dir.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            )
        };
        if r > 32 {
            Ok(())
        } else {
            Err(Error::other(format!("ShellExecuteW failed ({r})")))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io::Result;
    use std::process::{Command, Stdio};

    pub fn open(url: &str) -> Result<()> {
        let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        Command::new(program)
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
    }
}
