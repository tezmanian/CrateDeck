//! External drives: a background thread looks every few seconds which
//! drives are mounted and whether the music folders are reachable. It never
//! blocks the GUI (a hanging network drive only delays this thread).
//!
//! Drive ids: Windows volume serial, Linux file system UUID, macOS volume
//! UUID (from `diskutil`, read once per newly seen volume).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use library::volumes::{check, DriveCheck, Mount};
use library::VolumeRecord;

/// Music folders whose drive is not connected (read by analysis and stem
/// jobs, so they stop cleanly instead of failing).
static OFFLINE: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// Set the offline folders.
pub fn set_offline(roots: &[PathBuf]) {
    if let Ok(mut o) = OFFLINE.write() {
        *o = roots.to_vec();
    }
}

/// Is `path` on a drive that is not connected?
pub fn is_offline(path: &Path) -> bool {
    OFFLINE
        .read()
        .map(|o| o.iter().any(|r| path.starts_with(r)))
        .unwrap_or(false)
}

/// What the watcher thread needs to know.
#[derive(Default, Clone)]
pub struct Watched {
    /// Music folders.
    pub folders: Vec<PathBuf>,
    /// Their known drives.
    pub records: Vec<VolumeRecord>,
}

/// Handle of the drive watcher.
pub struct Drives {
    /// Folders and records the thread checks (updated by the app).
    pub watched: Arc<Mutex<Watched>>,
    /// Results.
    pub rx: Receiver<DriveCheck>,
    /// Last result.
    pub now: DriveCheck,
    /// Analysis jobs stopped because their drive went away.
    pub deferred_analysis: Vec<library::TrackId>,
    /// Stem jobs stopped because their drive went away.
    pub deferred_stems: Vec<library::TrackId>,
    /// Folders being synced after their drive came back (with its name).
    pub syncing: Vec<(PathBuf, String)>,
}

impl Drives {
    /// Start the background check (every `every`).
    pub fn start(every: Duration, wake: impl Fn() + Send + 'static) -> Self {
        let watched = Arc::new(Mutex::new(Watched::default()));
        let (tx, rx) = crossbeam_channel::bounded(4);
        let w = watched.clone();
        let _ = std::thread::Builder::new()
            .name("cratedeck-drives".into())
            .spawn(move || run(w, tx, every, wake));
        Self {
            watched,
            rx,
            now: DriveCheck::default(),
            deferred_analysis: Vec::new(),
            deferred_stems: Vec::new(),
            syncing: Vec::new(),
        }
    }

    /// Tell the thread the current folders and records.
    pub fn update(&self, folders: &[PathBuf], records: &[VolumeRecord]) {
        if let Ok(mut w) = self.watched.lock() {
            if w.folders != folders || w.records != records {
                w.folders = folders.to_vec();
                w.records = records.to_vec();
            }
        }
    }
}

fn run(w: Arc<Mutex<Watched>>, tx: Sender<DriveCheck>, every: Duration, wake: impl Fn()) {
    let mut last: Option<DriveCheck> = None;
    let mut cache = MountCache::default();
    #[cfg(windows)]
    win::quiet_errors();
    loop {
        let watched = w.lock().map(|w| w.clone()).unwrap_or_default();
        if !watched.folders.is_empty() {
            let mounts = cache.mounts();
            let c = check(&watched.folders, &watched.records, &mounts, &|p| p.is_dir());
            if last.as_ref() != Some(&c) {
                if tx.send(c.clone()).is_err() {
                    return;
                }
                wake();
                last = Some(c);
            }
        }
        std::thread::sleep(every);
    }
}

/// Mounted drives (ids of slow lookups are cached per mount point).
#[derive(Default)]
struct MountCache {
    // Only the macOS lookup (diskutil, slow) is cached; on other systems
    // the field is unused.
    #[allow(dead_code)]
    ids: std::collections::HashMap<PathBuf, (u64, String)>,
}

impl MountCache {
    #[cfg(windows)]
    fn mounts(&mut self) -> Vec<Mount> {
        win::mounts()
    }

    #[cfg(target_os = "linux")]
    fn mounts(&mut self) -> Vec<Mount> {
        linux::mounts()
    }

    #[cfg(target_os = "macos")]
    fn mounts(&mut self) -> Vec<Mount> {
        mac::mounts(&mut self.ids)
    }

    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    fn mounts(&mut self) -> Vec<Mount> {
        vec![Mount {
            id: String::new(),
            label: String::new(),
            mount: PathBuf::from("/"),
        }]
    }
}

#[cfg(windows)]
mod win {
    use super::Mount;
    use std::path::PathBuf;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(
            root: *const u16,
            name: *mut u16,
            name_len: u32,
            serial: *mut u32,
            max_component: *mut u32,
            flags: *mut u32,
            fs_name: *mut u16,
            fs_name_len: u32,
        ) -> i32;
        fn SetThreadErrorMode(mode: u32, old: *mut u32) -> i32;
    }

    /// No "insert a disk" dialogs for empty card readers on this thread.
    pub fn quiet_errors() {
        const SEM_FAILCRITICALERRORS: u32 = 1;
        let mut old = 0u32;
        // SAFETY: plain Win32 call with a valid out pointer.
        unsafe {
            SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut old);
        }
    }

    pub fn mounts() -> Vec<Mount> {
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        let mut out = Vec::new();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = char::from(b'A' + i as u8);
            let root = format!("{letter}:\\");
            let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `wide` is a NUL-terminated UTF-16 string.
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            if kind <= 1 {
                continue; // unknown / no root directory
            }
            let mut name = [0u16; 261];
            let mut serial = 0u32;
            // SAFETY: buffers are valid for the given lengths; unused out
            // parameters are null, which the API allows.
            let ok = unsafe {
                GetVolumeInformationW(
                    wide.as_ptr(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                    &mut serial,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                )
            };
            if ok == 0 {
                continue; // empty drive (card reader without card)
            }
            let n = name.iter().position(|c| *c == 0).unwrap_or(0);
            let label = String::from_utf16_lossy(&name[..n]);
            out.push(Mount {
                id: format!("{serial:08X}"),
                label: if label.is_empty() {
                    format!("{letter}:")
                } else {
                    label
                },
                mount: PathBuf::from(root),
            });
        }
        out
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Mount;
    use std::collections::HashMap;
    use std::path::PathBuf;

    /// `\040` and friends in /proc/self/mounts.
    fn unescape(s: &str) -> String {
        let mut out: Vec<u8> = Vec::new();
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' && i + 4 <= b.len() {
                let oct = std::str::from_utf8(&b[i + 1..i + 4]).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(oct, 8) {
                    out.push(v);
                    i += 4;
                    continue;
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn links(dir: &str) -> HashMap<PathBuf, String> {
        let mut m = HashMap::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if let Ok(dev) = std::fs::canonicalize(e.path()) {
                    m.insert(dev, unescape(&e.file_name().to_string_lossy()));
                }
            }
        }
        m
    }

    pub fn mounts() -> Vec<Mount> {
        let uuids = links("/dev/disk/by-uuid");
        let labels = links("/dev/disk/by-label");
        let text = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        let mut out = Vec::new();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let (Some(dev), Some(at)) = (parts.next(), parts.next()) else {
                continue;
            };
            let at = PathBuf::from(unescape(at));
            let dev = std::fs::canonicalize(dev).unwrap_or_else(|_| PathBuf::from(dev));
            let id = uuids.get(&dev).cloned().unwrap_or_default();
            // Without a UUID only the root and network shares count (by mount
            // point); pseudo file systems are skipped.
            let network = line.contains(" nfs") || line.contains(" cifs") || line.contains(" fuse");
            if id.is_empty() && at != std::path::Path::new("/") && !network {
                continue;
            }
            let label = labels.get(&dev).cloned().unwrap_or_else(|| {
                at.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "/".into())
            });
            out.push(Mount {
                id: if id.is_empty() {
                    format!("mount:{}", at.display())
                } else {
                    id
                },
                label,
                mount: at,
            });
        }
        out
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::Mount;
    use std::collections::HashMap;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    fn uuid_of(at: &Path) -> String {
        let out = std::process::Command::new("diskutil")
            .arg("info")
            .arg(at)
            .output();
        let Ok(out) = out else {
            return String::new();
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|l| {
                let l = l.trim();
                l.strip_prefix("Volume UUID:").map(|v| v.trim().to_string())
            })
            .unwrap_or_default()
    }

    pub fn mounts(cache: &mut HashMap<PathBuf, (u64, String)>) -> Vec<Mount> {
        let mut at: Vec<PathBuf> = vec![PathBuf::from("/")];
        if let Ok(rd) = std::fs::read_dir("/Volumes") {
            at.extend(rd.flatten().map(|e| e.path()));
        }
        let mut out = Vec::new();
        for p in at {
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            let dev = meta.dev();
            let id = match cache.get(&p) {
                Some((d, id)) if *d == dev => id.clone(),
                _ => {
                    let id = uuid_of(&p);
                    let id = if id.is_empty() {
                        format!("dev:{dev}")
                    } else {
                        id
                    };
                    cache.insert(p.clone(), (dev, id.clone()));
                    id
                }
            };
            let label = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "/".into());
            out.push(Mount {
                id,
                label,
                mount: p,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_set_matches_paths_below_a_root() {
        set_offline(&[PathBuf::from("/media/usb/Music")]);
        assert!(is_offline(Path::new("/media/usb/Music/a.mp3")));
        assert!(!is_offline(Path::new("/media/usb/Other/a.mp3")));
        set_offline(&[]);
    }

    #[cfg(windows)]
    #[test]
    fn the_system_drive_is_found() {
        let m = win::mounts();
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        assert!(
            m.iter()
                .any(|x| x.mount.to_string_lossy().starts_with(&sys) && !x.id.is_empty()),
            "{m:?}"
        );
    }
}
