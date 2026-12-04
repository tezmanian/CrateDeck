//! One-time migration from the old project name ("RustDeck") to CrateDeck.
//!
//! The settings folder, the library database (redb) and the stem cache live
//! in folders named after the app. When the new folder does not exist yet
//! but an old one does, the old folder is **copied** to the new place (via a
//! temporary folder, so an interrupted copy is retried on the next start).
//! The old folder is never deleted automatically. Files inside that carry
//! the old name (e.g. the log file) are renamed in the copy.

use std::path::{Path, PathBuf};

use crate::config::{self, APP_ID, APP_NAME};

/// Former app name; only used to find data of older versions.
pub const OLD_NAME: &str = "RustDeck";
/// Former lower-case id.
pub const OLD_ID: &str = "rustdeck";

/// Result of one folder migration, logged once logging is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Old folder copied to the new location.
    Migrated { from: PathBuf, to: PathBuf },
    /// Copy failed; the app starts with an empty new folder.
    Failed {
        from: PathBuf,
        to: PathBuf,
        error: String,
    },
}

/// Migrate the config and data folders. Call before anything creates the new
/// folders (logging, config load).
pub fn run() -> Vec<Outcome> {
    let mut pairs: Vec<(Option<PathBuf>, PathBuf)> = vec![
        (dirs::config_dir(), config::config_dir()),
        (dirs::data_dir(), config::data_dir()),
    ];
    // On Windows/macOS config and data share one folder – migrate it once.
    pairs.dedup_by(|a, b| a.1 == b.1);
    let mut out = Vec::new();
    for (base, new) in pairs {
        let Some(base) = base else { continue };
        if let Some(o) = migrate_dir(&base, &new) {
            out.push(o);
        }
    }
    out
}

/// Copy `<base>/RustDeck` (or `<base>/rustdeck`) to `new` if `new` is missing
/// or holds no files yet (only empty sub-folders, e.g. created by a cache
/// lookup before the first real start).
pub fn migrate_dir(base: &Path, new: &Path) -> Option<Outcome> {
    if has_files(new) {
        return None;
    }
    let old = [OLD_NAME, OLD_ID]
        .iter()
        .map(|n| base.join(n))
        .find(|p| p.is_dir())?;
    let tmp = new.with_file_name(format!("{APP_NAME}.migration-tmp"));
    let result = (|| -> std::io::Result<()> {
        if tmp.exists() {
            std::fs::remove_dir_all(&tmp)?;
        }
        copy_tree(&old, &tmp)?;
        if new.exists() {
            // Contains no files (checked above) – only empty folders.
            std::fs::remove_dir_all(new)?;
        }
        std::fs::rename(&tmp, new)
    })();
    Some(match result {
        Ok(()) => Outcome::Migrated {
            from: old,
            to: new.to_path_buf(),
        },
        Err(e) => Outcome::Failed {
            from: old,
            to: new.to_path_buf(),
            error: e.to_string(),
        },
    })
}

/// Does the folder (recursively) contain at least one file?
fn has_files(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|e| match e.file_type() {
        Ok(t) if t.is_dir() => has_files(&e.path()),
        Ok(_) => true,
        Err(_) => true, // unknown entry: treat as data, never overwrite
    })
}

/// Recursive copy; file names containing the old id get the new one.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = rename_file(&entry.file_name().to_string_lossy());
        let target = to.join(name);
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// `rustdeck.log` → `cratedeck.log`, `RustDeck.toml` → `CrateDeck.toml`.
pub fn rename_file(name: &str) -> String {
    name.replace(OLD_NAME, APP_NAME).replace(OLD_ID, APP_ID)
}

/// Write the outcomes to the log.
pub fn log(outcomes: &[Outcome]) {
    for o in outcomes {
        match o {
            Outcome::Migrated { from, to } => tracing::info!(
                "Daten von {OLD_NAME} übernommen: {} → {} (der alte Ordner bleibt erhalten \
                 und kann gelöscht werden)",
                from.display(),
                to.display()
            ),
            Outcome::Failed { from, to, error } => tracing::warn!(
                "Übernahme von {} nach {} fehlgeschlagen: {error} – neuer Versuch beim nächsten Start",
                from.display(),
                to.display()
            ),
        }
    }
}

/// Library entries that point into the old data folder (demo tracks) are
/// redirected to the copy in the new folder; old stem source labels are
/// renamed.
pub fn fix_library(lib: &mut library::Library) {
    let new_data = config::data_dir();
    let old_data: Vec<PathBuf> = dirs::data_dir()
        .map(|b| vec![b.join(OLD_NAME), b.join(OLD_ID)])
        .unwrap_or_default();
    let old_label = format!("{OLD_NAME} DSP");
    let changes: Vec<(library::TrackId, Option<PathBuf>, bool)> = lib
        .tracks()
        .iter()
        .filter_map(|t| {
            let path = old_data.iter().find_map(|old| {
                let rel = t.path.strip_prefix(old).ok()?;
                let p = new_data.join(rel);
                p.is_file().then_some(p)
            });
            let label = t.stems_source == old_label;
            (path.is_some() || label).then_some((t.id, path, label))
        })
        .collect();
    if changes.is_empty() {
        return;
    }
    for (id, path, label) in &changes {
        let _ = lib.update(*id, |t| {
            if let Some(p) = path {
                t.path = p.clone();
            }
            if *label {
                t.stems_source = format!("{APP_NAME} DSP");
            }
        });
    }
    tracing::info!(
        "Bibliothek an neuen Namen angepasst: {} Einträge",
        changes.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_old_folder_once_and_keeps_it() {
        let base = std::env::temp_dir().join(format!("cratedeck_migrate_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let old = base.join(OLD_NAME);
        std::fs::create_dir_all(old.join("Stems").join("7")).unwrap();
        std::fs::write(old.join("library.redb"), b"db").unwrap();
        std::fs::write(old.join("rustdeck.log"), b"log").unwrap();
        std::fs::write(old.join("Stems").join("7").join("vocals.flac"), b"v").unwrap();

        let new = base.join(APP_NAME);
        // An empty new folder (only sub-folders) must not block the migration.
        std::fs::create_dir_all(new.join("Stems")).unwrap();
        let o = migrate_dir(&base, &new).expect("migrated");
        assert!(matches!(o, Outcome::Migrated { .. }));
        assert_eq!(std::fs::read(new.join("library.redb")).unwrap(), b"db");
        assert!(new.join("cratedeck.log").is_file());
        assert!(new.join("Stems").join("7").join("vocals.flac").is_file());
        assert!(old.join("library.redb").is_file(), "old folder stays");
        // Second start: new folder exists → nothing happens.
        assert!(migrate_dir(&base, &new).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn nothing_to_migrate() {
        let base =
            std::env::temp_dir().join(format!("cratedeck_migrate_none_{}", std::process::id()));
        assert!(migrate_dir(&base, &base.join(APP_NAME)).is_none());
    }
}
