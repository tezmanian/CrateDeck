//! Managing sampler banks on disk: list, create, rename, duplicate, delete,
//! export/import as ZIP, copy slots between banks and relink moved files.
//!
//! Everything works on a bank folder passed in (normally
//! [`Bank::dir`]), so it can be tested with temporary folders. Only bank
//! files are ever deleted – never audio files.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::sampler::{Bank, SlotDef};

/// Largest audio file accepted from an imported ZIP (bytes).
pub const MAX_IMPORT_FILE: u64 = 200 * 1024 * 1024;

/// A ZIP entry name that is exactly one plain path component (no drive
/// prefix, root, `..` or separator) – safe to join to a target folder.
pub fn safe_entry_name(name: &str) -> bool {
    use std::path::Component;
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return false;
    }
    let mut c = Path::new(name).components();
    matches!((c.next(), c.next()), (Some(Component::Normal(_)), None))
}

/// Name used when the last bank was deleted.
pub const STANDARD_BANK: &str = "Standard";

/// A bank file in the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct BankInfo {
    /// Bank name (file name without `.toml`).
    pub name: String,
    /// Slots that reference a file.
    pub used: usize,
    /// Why the file could not be read (shown as "not readable").
    pub error: Option<String>,
}

/// All bank files, readable or not, sorted by name.
pub fn list_detailed(dir: &Path) -> Vec<BankInfo> {
    Bank::list_in(dir)
        .into_iter()
        .map(|name| match Bank::load_from(dir, &name) {
            Ok(b) => BankInfo {
                used: b.slots.iter().filter(|s| s.path.is_some()).count(),
                name,
                error: None,
            },
            Err(e) => BankInfo {
                name,
                used: 0,
                error: Some(e),
            },
        })
        .collect()
}

fn exists(dir: &Path, name: &str) -> bool {
    Bank::file_in(dir, name).exists()
}

fn check_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(tr_owned(
            "Bitte einen Namen eingeben",
            "Please enter a name",
        ));
    }
    Ok(n.to_string())
}

fn tr_owned(de: &str, en: &str) -> String {
    if crate::i18n::is_en() { en } else { de }.to_string()
}

/// A free name: `base`, `base (2)`, `base (3)` …
pub fn unique_name(dir: &Path, base: &str) -> String {
    if !exists(dir, base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| !exists(dir, n))
        .unwrap_or_else(|| base.to_string())
}

/// Create an empty bank. Fails if the name is taken.
pub fn create(dir: &Path, name: &str) -> Result<String, String> {
    let name = check_name(name)?;
    if exists(dir, &name) {
        return Err(tf!(
            "Eine Bank „{name}“ gibt es schon",
            "A bank “{name}” already exists"
        ));
    }
    Bank {
        name: name.clone(),
        ..Default::default()
    }
    .save_in(dir)?;
    Ok(name)
}

/// Rename a bank (file and `name` inside). Conflicts are reported, never
/// overwritten.
pub fn rename(dir: &Path, old: &str, new: &str) -> Result<String, String> {
    let new = check_name(new)?;
    if new == old {
        return Ok(new);
    }
    let same_file = Bank::file_in(dir, old) == Bank::file_in(dir, &new)
        || Bank::file_in(dir, old).to_string_lossy().to_lowercase()
            == Bank::file_in(dir, &new).to_string_lossy().to_lowercase();
    if exists(dir, &new) && !same_file {
        return Err(tf!(
            "Eine Bank „{new}“ gibt es schon",
            "A bank “{new}” already exists"
        ));
    }
    let mut b = Bank::load_from(dir, old)?;
    b.name = new.clone();
    let old_file = Bank::file_in(dir, old);
    // Write the new file first, then remove the old one.
    let tmp = dir.join(format!(".rename-{}.toml", std::process::id()));
    let text = toml::to_string_pretty(&b).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::remove_file(&old_file).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, Bank::file_in(dir, &new)).map_err(|e| e.to_string())?;
    Ok(new)
}

/// Copy a bank under a free name ("Club (2)"). Returns the new name.
pub fn duplicate(dir: &Path, name: &str) -> Result<String, String> {
    let mut b = Bank::load_from(dir, name)?;
    b.name = unique_name(dir, name);
    b.save_in(dir)?;
    Ok(b.name)
}

/// Delete a bank file (audio files are never touched). If it was the
/// active bank, returns the bank to switch to; at least one bank always
/// remains (an empty "Standard" is created when needed).
pub fn delete(dir: &Path, name: &str, active: &str) -> Result<Option<String>, String> {
    let file = Bank::file_in(dir, name);
    if !file.exists() {
        return Err(tf!(
            "Bank „{name}“ nicht gefunden",
            "Bank “{name}” not found"
        ));
    }
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    let rest = Bank::list_in(dir);
    let fallback = if rest.is_empty() {
        create(dir, STANDARD_BANK)?
    } else {
        // Prefer a readable bank.
        rest.iter()
            .find(|n| Bank::load_from(dir, n).is_ok())
            .cloned()
            .unwrap_or_else(|| rest[0].clone())
    };
    Ok((name == active || rest.is_empty()).then_some(fallback))
}

/// Copy a slot into the first free slot of another bank. Returns the slot.
pub fn copy_slot_to_bank(dir: &Path, def: &SlotDef, bank: &str) -> Result<usize, String> {
    let mut b = Bank::load_from(dir, bank)?;
    let k = b
        .slots
        .iter()
        .position(|s| s.path.is_none())
        .ok_or_else(|| tf!("Bank „{bank}“ ist voll", "Bank “{bank}” is full"))?;
    b.slots[k] = def.clone();
    b.save_in(dir)?;
    Ok(k)
}

/// Slots whose file is missing, in all banks: (bank, slot, path).
pub fn missing_files(dir: &Path) -> Vec<(String, usize, PathBuf)> {
    let mut out = Vec::new();
    for name in Bank::list_in(dir) {
        if let Ok(b) = Bank::load_from(dir, &name) {
            for (k, s) in b.slots.iter().enumerate() {
                if let Some(p) = &s.path {
                    if !p.is_file() {
                        out.push((name.clone(), k, p.clone()));
                    }
                }
            }
        }
    }
    out
}

/// Point every slot (in all banks) that uses `old` to `new`. Returns the
/// number of slots changed.
pub fn relink(dir: &Path, old: &Path, new: &Path) -> Result<usize, String> {
    let mut n = 0;
    for name in Bank::list_in(dir) {
        let Ok(mut b) = Bank::load_from(dir, &name) else {
            continue;
        };
        let mut changed = false;
        for s in &mut b.slots {
            if s.path.as_deref() == Some(old) {
                s.path = Some(new.to_path_buf());
                changed = true;
                n += 1;
            }
        }
        if changed {
            b.save_in(dir)?;
        }
    }
    Ok(n)
}

/// Point every slot below folder `from` to the same place below `to` (a
/// drive got a new letter or mount point). Returns the slots changed.
pub fn relink_prefix(dir: &Path, from: &Path, to: &Path) -> Result<usize, String> {
    let mut n = 0;
    for name in Bank::list_in(dir) {
        let Ok(mut b) = Bank::load_from(dir, &name) else {
            continue;
        };
        let mut changed = false;
        for s in &mut b.slots {
            let new = s
                .path
                .as_deref()
                .and_then(|p| p.strip_prefix(from).ok())
                .map(|rest| to.join(rest));
            if let Some(p) = new {
                s.path = Some(p);
                changed = true;
                n += 1;
            }
        }
        if changed {
            b.save_in(dir)?;
        }
    }
    Ok(n)
}

/// Export a bank as ZIP: `bank.toml` plus copies of all used audio files
/// under `audio/` (paths in the TOML are made relative). Returns the
/// number of audio files.
pub fn export_zip(dir: &Path, name: &str, zip_path: &Path) -> Result<usize, String> {
    let mut b = Bank::load_from(dir, name)?;
    let file = std::fs::File::create(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut used: Vec<(PathBuf, String)> = Vec::new();
    for s in &mut b.slots {
        let Some(p) = s.path.clone() else { continue };
        if !p.is_file() {
            continue;
        }
        let entry = match used.iter().find(|(q, _)| *q == p) {
            Some((_, e)) => e.clone(),
            None => {
                let fname = p
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_else(|| "sample".into());
                let mut e = format!("audio/{fname}");
                let mut i = 2;
                while used.iter().any(|(_, x)| *x == e) {
                    e = format!("audio/{i}-{fname}");
                    i += 1;
                }
                let mut data = Vec::new();
                std::fs::File::open(&p)
                    .and_then(|mut f| f.read_to_end(&mut data))
                    .map_err(|e| e.to_string())?;
                zip.start_file(e.as_str(), opts)
                    .map_err(|e| e.to_string())?;
                zip.write_all(&data).map_err(|e| e.to_string())?;
                used.push((p.clone(), e.clone()));
                e
            }
        };
        s.path = Some(PathBuf::from(entry));
    }
    zip.start_file("bank.toml", opts)
        .map_err(|e| e.to_string())?;
    let text = toml::to_string_pretty(&b).map_err(|e| e.to_string())?;
    zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(used.len())
}

/// Import a bank ZIP: audio goes to `samples_dir/<bank name>/`, paths are
/// rewritten, a taken bank name gets " (2)". Returns the bank name.
pub fn import_zip(zip_path: &Path, dir: &Path, samples_dir: &Path) -> Result<String, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut text = String::new();
    zip.by_name("bank.toml")
        .map_err(|_| tr_owned("Keine bank.toml im ZIP", "No bank.toml in the ZIP"))?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let mut b: Bank = toml::from_str(&text).map_err(|e| e.to_string())?;
    b.slots
        .resize(core_audio::params::SAMPLER_SLOTS, SlotDef::default());
    let base = if b.name.trim().is_empty() {
        "Import".to_string()
    } else {
        b.name.trim().to_string()
    };
    b.name = unique_name(dir, &base);
    let target = samples_dir.join(Bank::file_in(Path::new(""), &b.name).with_extension(""));
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    // Slots sharing one file keep sharing it after the import.
    let mut done: Vec<(String, PathBuf)> = Vec::new();
    for s in &mut b.slots {
        let Some(rel) = s.path.clone() else { continue };
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if let Some((_, d)) = done.iter().find(|(r, _)| *r == rel_s) {
            s.path = Some(d.clone());
            continue;
        }
        // Only plain file names inside the ZIP's audio/ folder: no drive
        // prefixes ("C:x.wav"), roots, ".." or separators.
        let Some(fname) = rel_s.strip_prefix("audio/").filter(|f| safe_entry_name(f)) else {
            s.path = None;
            continue;
        };
        let mut entry = match zip.by_name(&rel_s) {
            Ok(e) => e,
            Err(_) => {
                s.path = None;
                continue;
            }
        };
        let mut dest = target.join(fname);
        let mut i = 2;
        while dest.exists() {
            dest = target.join(format!("{i}-{fname}"));
            i += 1;
        }
        if entry.size() > MAX_IMPORT_FILE {
            s.path = None;
            continue;
        }
        let mut out = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
        // Never trust the size in the header alone (ZIP bombs).
        let copied = std::io::copy(&mut (&mut entry).take(MAX_IMPORT_FILE + 1), &mut out)
            .map_err(|e| e.to_string())?;
        drop(out);
        if copied > MAX_IMPORT_FILE {
            let _ = std::fs::remove_file(&dest);
            s.path = None;
            continue;
        }
        done.push((rel_s.clone(), dest.clone()));
        s.path = Some(dest);
    }
    b.save_in(dir)?;
    Ok(b.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cratedeck_banks_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn rename_duplicate_delete() {
        let dir = tmp("ops");
        create(&dir, "Club").unwrap();
        create(&dir, "Hochzeit").unwrap();
        assert!(create(&dir, "Club").is_err(), "name conflict");
        // Rename onto an existing name is refused, nothing overwritten.
        assert!(rename(&dir, "Club", "Hochzeit").is_err());
        assert_eq!(rename(&dir, "Club", "Party").unwrap(), "Party");
        assert_eq!(Bank::list_in(&dir), vec!["Hochzeit", "Party"]);
        assert_eq!(Bank::load_from(&dir, "Party").unwrap().name, "Party");
        // Duplicate gets a free name.
        assert_eq!(duplicate(&dir, "Party").unwrap(), "Party (2)");
        // Deleting the active bank switches to another one.
        let next = delete(&dir, "Party", "Party").unwrap();
        assert!(next.is_some());
        assert!(!Bank::file_in(&dir, "Party").exists());
        // Deleting a non-active bank keeps the active one.
        assert_eq!(delete(&dir, "Party (2)", "Hochzeit").unwrap(), None);
        // The last bank: an empty "Standard" remains.
        assert_eq!(
            delete(&dir, "Hochzeit", "Hochzeit").unwrap().as_deref(),
            Some(STANDARD_BANK)
        );
        assert_eq!(Bank::list_in(&dir), vec![STANDARD_BANK]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_files_are_listed_not_fatal() {
        let dir = tmp("broken");
        create(&dir, "Gut").unwrap();
        std::fs::write(dir.join("Kaputt.toml"), "this is = = not toml [").unwrap();
        let list = list_detailed(&dir);
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|b| b.name == "Kaputt" && b.error.is_some()));
        assert!(list.iter().any(|b| b.name == "Gut" && b.error.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_import_roundtrip() {
        let dir = tmp("zip_src");
        let audio = dir.join("horn.wav");
        std::fs::write(&audio, b"RIFF-fake-audio").unwrap();
        let mut b = Bank {
            name: "Club".into(),
            ..Default::default()
        };
        b.slots[0] = SlotDef {
            path: Some(audio.clone()),
            name: "Horn".into(),
            volume: 0.5,
            ..Default::default()
        };
        b.slots[5] = b.slots[0].clone();
        b.save_in(&dir).unwrap();
        let zip_path = dir.join("club.zip");
        assert_eq!(export_zip(&dir, "Club", &zip_path).unwrap(), 1);

        let dst = tmp("zip_dst");
        let samples = dst.join("samples");
        create(&dst, "Club").unwrap(); // name taken → "Club (2)"
        let name = import_zip(&zip_path, &dst, &samples).unwrap();
        assert_eq!(name, "Club (2)");
        let back = Bank::load_from(&dst, &name).unwrap();
        let p = back.slots[0].path.clone().unwrap();
        assert!(p.starts_with(&samples), "{p:?}");
        assert_eq!(std::fs::read(&p).unwrap(), b"RIFF-fake-audio");
        assert_eq!(back.slots[5].path, back.slots[0].path);
        assert_eq!(back.slots[0].name, "Horn");
        assert_eq!(back.slots[0].volume, 0.5);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn unsafe_zip_names_are_rejected() {
        for bad in [
            "C:x.wav",
            "..\\x.wav",
            "/x.wav",
            "../x.wav",
            "a/b.wav",
            "",
            "..",
        ] {
            assert!(!safe_entry_name(bad), "{bad:?} accepted");
        }
        for good in ["horn.wav", "2-drum loop.flac", "Vocal (2).mp3"] {
            assert!(safe_entry_name(good), "{good:?} rejected");
        }
        // A crafted bank pointing outside the target folder imports nothing
        // there and leaves those slots empty.
        let src = tmp("zip_evil");
        let zip_path = src.join("evil.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default();
            let mut bank = Bank {
                name: "Evil".into(),
                ..Default::default()
            };
            for (k, n) in [
                "audio/C:x.wav",
                "audio/..\\x.wav",
                "audio//x.wav",
                "audio/ok.wav",
            ]
            .iter()
            .enumerate()
            {
                bank.slots[k].path = Some(PathBuf::from(n));
                z.start_file(*n, o).unwrap();
                z.write_all(b"data").unwrap();
            }
            z.start_file("bank.toml", o).unwrap();
            z.write_all(toml::to_string(&bank).unwrap().as_bytes())
                .unwrap();
            z.finish().unwrap();
        }
        let dst = tmp("zip_evil_dst");
        let samples = dst.join("samples");
        let name = import_zip(&zip_path, &dst, &samples).unwrap();
        let b = Bank::load_from(&dst, &name).unwrap();
        assert_eq!(b.slots[0].path, None);
        assert_eq!(b.slots[1].path, None);
        assert_eq!(b.slots[2].path, None);
        let ok = b.slots[3].path.clone().unwrap();
        assert!(ok.starts_with(&samples));
        assert!(!dst.join("x.wav").exists() && !samples.join("x.wav").exists());
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&dst);
    }

    #[test]
    fn copy_to_bank_relink_and_missing() {
        let dir = tmp("relink");
        create(&dir, "A").unwrap();
        let def = SlotDef {
            path: Some(PathBuf::from("/old/place/horn.wav")),
            name: "Horn".into(),
            ..Default::default()
        };
        assert_eq!(copy_slot_to_bank(&dir, &def, "A").unwrap(), 0);
        assert_eq!(copy_slot_to_bank(&dir, &def, "A").unwrap(), 1);
        assert_eq!(missing_files(&dir).len(), 2);
        let new = dir.join("horn.wav");
        std::fs::write(&new, b"x").unwrap();
        assert_eq!(
            relink(&dir, Path::new("/old/place/horn.wav"), &new).unwrap(),
            2
        );
        assert!(missing_files(&dir).is_empty());
        // The drive of the samples gets a new place.
        let moved = dir.join("E").join("horn.wav");
        assert_eq!(relink_prefix(&dir, &dir, &dir.join("E")).unwrap(), 2);
        let b = Bank::load_from(&dir, "A").unwrap();
        assert_eq!(b.slots[0].path.as_deref(), Some(moved.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// App side
// ---------------------------------------------------------------------------

/// Drag payload of a sampler pad (move/copy a slot).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotDrag(pub usize);

impl crate::app::CrateDeckApp {
    fn bank_result<T>(&mut self, r: Result<T, String>, ok: impl FnOnce(&T) -> String) -> Option<T> {
        match r {
            Ok(v) => {
                let m = ok(&v);
                self.set_status(m, false);
                Some(v)
            }
            Err(e) => {
                self.set_status(e, true);
                None
            }
        }
    }

    /// New empty bank (and switch to it).
    pub fn bank_create(&mut self, name: &str, ctx: &eframe::egui::Context) {
        let r = create(&Bank::dir(), name);
        if let Some(n) = self.bank_result(r, |n| tf!("Bank „{n}“ angelegt", "Bank “{n}” created"))
        {
            self.sampler_switch_bank(&n, ctx);
        }
    }

    /// Rename a bank; the active bank and the "last used" setting follow.
    pub fn bank_rename(&mut self, old: &str, new: &str) -> bool {
        let r = rename(&Bank::dir(), old, new);
        let Some(n) = self.bank_result(r, |n| {
            tf!("Bank umbenannt in „{n}“", "Bank renamed to “{n}”")
        }) else {
            return false;
        };
        if self.sampler.bank.name == old {
            self.sampler.bank.name = n.clone();
            self.cfg.sampler_bank = n;
        }
        true
    }

    /// Duplicate a bank.
    pub fn bank_duplicate(&mut self, name: &str) {
        let r = duplicate(&Bank::dir(), name);
        self.bank_result(r, |n| tf!("Bank kopiert als „{n}“", "Bank copied as “{n}”"));
    }

    /// Delete a bank file (switching away first if it is active).
    pub fn bank_delete(&mut self, name: &str, ctx: &eframe::egui::Context) {
        let active = self.sampler.bank.name.clone();
        let r = delete(&Bank::dir(), name, &active);
        if let Some(Some(next)) = self.bank_result(r, |_| {
            tf!("Bank „{name}“ gelöscht", "Bank “{name}” deleted")
        }) {
            self.sampler_switch_bank(&next, ctx);
        }
    }

    /// Export a bank as ZIP (file dialog).
    pub fn bank_export(&mut self, name: &str) {
        let Some(path) = rfd::FileDialog::new()
            .set_title(crate::i18n::tr("Sampler-Bank exportieren"))
            .set_file_name(format!("{name}.zip"))
            .add_filter("ZIP", &["zip"])
            .save_file()
        else {
            return;
        };
        let r = export_zip(&Bank::dir(), name, &path);
        self.bank_result(r, |n| {
            tf!(
                "Bank exportiert: {} ({n} Audiodateien)",
                "Bank exported: {} ({n} audio files)",
                path.display()
            )
        });
    }

    /// Import a bank ZIP (file dialog); audio goes into the sample folder.
    pub fn bank_import(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title(crate::i18n::tr("Sampler-Bank importieren"))
            .add_filter("ZIP", &["zip"])
            .pick_file()
        else {
            return;
        };
        let r = import_zip(&path, &Bank::dir(), &crate::samples::default_dir());
        self.bank_result(r, |n| tf!("Bank „{n}“ importiert", "Bank “{n}” imported"));
        self.samples_rescan();
    }

    /// Pad dropped on another pad: swap, or copy with Ctrl/Cmd.
    pub fn sampler_slot_drop(
        &mut self,
        from: usize,
        to: usize,
        copy: bool,
        ctx: &eframe::egui::Context,
    ) {
        if from == to {
            return;
        }
        if copy {
            self.sampler.bank.copy_slot(from, to);
        } else {
            self.sampler.bank.swap_slots(from, to);
            self.engine.send(core_audio::Command::SamplerStop(from));
        }
        self.engine.send(core_audio::Command::SamplerStop(to));
        self.sampler_reload(from, ctx);
        self.sampler_reload(to, ctx);
        self.sampler_save();
    }

    /// Copy a slot of the active bank into another bank.
    pub fn sampler_copy_to_bank(&mut self, slot: usize, bank: &str) {
        let def = self.sampler.bank.slots[slot].clone();
        let r = copy_slot_to_bank(&Bank::dir(), &def, bank);
        self.bank_result(r, |k| {
            tf!(
                "In Bank „{bank}“ kopiert (Slot {})",
                "Copied to bank “{bank}” (slot {})",
                k + 1
            )
        });
    }

    /// Relink a moved file in all banks (file dialog for the new place).
    pub fn sampler_relink(&mut self, old: &Path, ctx: &eframe::egui::Context) {
        let Some(new) = rfd::FileDialog::new()
            .set_title(crate::i18n::tr("Datei suchen …"))
            .set_file_name(
                old.file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default(),
            )
            .pick_file()
        else {
            return;
        };
        // Save pending changes of the active bank first, then reload it.
        self.sampler_save();
        let r = relink(&Bank::dir(), old, &new);
        if self
            .bank_result(r, |n| tf!("{n} Slots neu verknüpft", "{n} slots relinked"))
            .is_some()
        {
            let name = self.sampler.bank.name.clone();
            if let Ok(b) = Bank::load_from(&Bank::dir(), &name) {
                self.sampler.bank = b;
                self.sampler_reload_all(ctx);
            }
        }
    }
}
