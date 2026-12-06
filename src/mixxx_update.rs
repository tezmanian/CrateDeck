//! "Mappings aus Mixxx laden …": download a Mixxx release (source archive of
//! a tag from GitHub), unpack **only** `res/controllers`, list the MIDI
//! mappings with the coverage of the trial run, and remember version and
//! checksums so that updating shows only what changed.
//!
//! Never runs on its own: the user starts it and confirms the download.
//! Foreign script code only becomes active when the user takes a mapping
//! over, and then runs sandboxed (see `crates/mixxx-script`).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config;
use sha2::{Digest, Sha256};

/// Where a release comes from.
pub fn zip_url(tag: &str) -> String {
    format!("https://github.com/mixxxdj/mixxx/archive/refs/tags/{tag}.zip")
}

/// A tag name is letters, digits, dots, dashes and underscores only.
pub fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() < 64
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The newest release tag (one small request to the GitHub API).
pub fn latest_tag() -> Result<String, String> {
    let resp = ureq::get("https://api.github.com/repos/mixxxdj/mixxx/releases/latest")
        .set("User-Agent", "CrateDeck")
        .call()
        .map_err(|e| e.to_string())?;
    let mut body = String::new();
    resp.into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    v["tag_name"]
        .as_str()
        .map(str::to_string)
        .filter(|t| valid_tag(t))
        .ok_or_else(|| "keine Version gefunden".to_string())
}

/// Download `url` into `dest`; returns the SHA-256 of the file (hex).
pub fn download(url: &str, dest: &Path) -> Result<String, String> {
    let resp = ureq::get(url)
        .set("User-Agent", "CrateDeck")
        .call()
        .map_err(|e| e.to_string())?;
    let mut r = resp.into_reader();
    let mut f = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = r.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Is `rel` a plain relative path inside the target folder (no `..`, no
/// root, no drive letter)?
pub fn is_safe(rel: &Path) -> bool {
    !rel.as_os_str().is_empty()
        && rel
            .components()
            .all(|c| matches!(c, Component::Normal(n) if !n.to_string_lossy().contains(':')))
}

/// Unpack the files of `res/controllers` of a Mixxx source archive into
/// `dest` (as `dest/<file>`). Everything else in the archive is ignored.
/// Returns the number of files written.
/// Largest single file, all files together, and number of files.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Bytes per file.
    pub file: u64,
    /// Bytes in total.
    pub total: u64,
    /// Number of files.
    pub files: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            file: 4 * 1024 * 1024,
            total: 64 * 1024 * 1024,
            files: 5000,
        }
    }
}

/// Read at most `max` bytes: `None` if the source has more (the size in an
/// archive is only what it *claims*).
pub fn read_limited(r: &mut impl Read, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    r.take(max + 1).read_to_end(&mut data)?;
    Ok((data.len() as u64 <= max).then_some(data))
}

pub fn extract_controllers(zip_path: &Path, dest: &Path) -> Result<usize, String> {
    extract_with_limits(zip_path, dest, Limits::default())
}

/// [`extract_controllers`] with chosen limits.
pub fn extract_with_limits(zip_path: &Path, dest: &Path, limits: Limits) -> Result<usize, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let (mut n, mut total) = (0usize, 0u64);
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        if entry.name().is_ok_and(|n| n.contains('\\')) {
            continue; // backslashes in a name: skipped
        }
        let Some(name) = entry.enclosed_name() else {
            continue; // unsafe name inside the archive: skipped
        };
        // "mixxx-2.5.0/res/controllers/…": drop the first folder.
        let mut parts = name.components();
        parts.next();
        let rest: PathBuf = parts.collect();
        let Ok(rel) = rest.strip_prefix("res/controllers") else {
            continue;
        };
        if !is_safe(rel) {
            continue;
        }
        // Only small text files that mappings are made of.
        let ext = rel.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "xml" | "js") || entry.size() > limits.file {
            continue;
        }
        let out = dest.join(rel);
        if !out.starts_with(dest) {
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        // Read with a real limit, not the size the archive says.
        let Some(data) = read_limited(&mut entry, limits.file).map_err(|e| e.to_string())? else {
            continue;
        };
        total += data.len() as u64;
        if n >= limits.files || total > limits.total {
            return Err("Das Archiv ist größer als erlaubt".to_string());
        }
        std::fs::write(&out, data).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

/// What is remembered about the loaded release and the taken-over mappings.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct State {
    /// Release tag.
    pub tag: String,
    /// SHA-256 of the downloaded archive.
    pub sha256: String,
    /// Taken-over mappings: file name → checksum of XML and scripts.
    pub taken: BTreeMap<String, String>,
}

/// Checksum of a mapping: its XML and the script files it names.
pub fn mapping_hash(xml_path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(xml_path).ok()?;
    let preset = midi::mixxx::parse_xml(&text).ok()?;
    let dir = xml_path.parent()?;
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    for f in &preset.scripts {
        if mixxx_script::library(&f.filename).is_some() {
            continue; // shipped with CrateDeck
        }
        h.update(f.filename.as_bytes());
        if let Ok(s) = std::fs::read(dir.join(&f.filename)) {
            h.update(&s);
        }
    }
    Some(hex(&h.finalize()))
}

/// A mapping found in a loaded release.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// XML file name.
    pub file: String,
    /// Mapping name.
    pub name: String,
    /// Coverage line (with the trial run).
    pub summary: String,
    /// Checksum of XML and scripts.
    pub hash: String,
    /// New or changed against what was taken over before.
    pub changed: bool,
}

/// List the MIDI mappings of an unpacked `res/controllers` with their
/// coverage; `taken` is what was taken over before.
pub fn scan(dir: &Path, taken: &BTreeMap<String, String>, english: bool) -> Vec<Candidate> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return v;
    };
    for e in rd.flatten() {
        let p = e.path();
        let file = e.file_name().to_string_lossy().to_string();
        if !file.ends_with(".midi.xml") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(preset) = midi::mixxx::parse_xml(&text) else {
            continue;
        };
        let mut imported = midi::mixxx::import(&preset);
        if !preset.scripts.is_empty() {
            let d = dir.to_path_buf();
            if let Ok(pr) =
                mixxx_script::probe::probe(&text, move |n| std::fs::read_to_string(d.join(n)).ok())
            {
                let err = pr.init_error.clone().or_else(|| {
                    pr.handlers_failed
                        .first()
                        .map(|h| format!("{}: {}", h.0, h.1))
                });
                imported
                    .coverage
                    .apply_probe(pr.passed(), err, &pr.missing_controls);
            }
        }
        let hash = mapping_hash(&p).unwrap_or_default();
        let changed = taken.get(&file) != Some(&hash);
        v.push(Candidate {
            file,
            name: imported.mapping.name.clone(),
            summary: imported.coverage.summary(english),
            hash,
            changed,
        });
    }
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

/// Folder of the downloaded releases.
pub fn source_dir() -> PathBuf {
    config::config_dir().join("midi").join("mixxx-source")
}

/// Read the remembered state.
pub fn load_state() -> State {
    std::fs::read_to_string(source_dir().join("state.toml"))
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

/// Remember the state.
pub fn save_state(s: &State) -> Result<(), String> {
    std::fs::create_dir_all(source_dir()).map_err(|e| e.to_string())?;
    let t = toml::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(source_dir().join("state.toml"), t).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(path: &Path, entries: &[(&str, &str)]) {
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default();
        for (n, c) in entries {
            z.start_file(*n, o).unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cratedeck_mixxx_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_res_controllers_is_unpacked_and_nothing_leaves_the_folder() {
        let d = tmp("zip");
        let z = d.join("a.zip");
        make_zip(
            &z,
            &[
                ("mixxx-2.5.0/res/controllers/Test.midi.xml", "<x/>"),
                ("mixxx-2.5.0/res/controllers/Test-scripts.js", "var a;"),
                ("mixxx-2.5.0/res/controllers/sub/more.js", "var b;"),
                ("mixxx-2.5.0/res/controllers/readme.md", "no"),
                ("mixxx-2.5.0/src/main.cpp", "int main(){}"),
                ("mixxx-2.5.0/res/skins/a.xml", "no"),
                ("mixxx-2.5.0/res/controllers/../../../evil.js", "bad"),
                ("../outside.js", "bad"),
            ],
        );
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let n = extract_controllers(&z, &out).unwrap();
        let listing: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(n, 3, "{listing:?}");
        assert!(out.join("Test.midi.xml").is_file());
        assert!(out.join("sub").join("more.js").is_file());
        assert!(!out.join("readme.md").exists() && !out.join("main.cpp").exists());
        assert!(!d.join("evil.js").exists() && !d.join("outside.js").exists());
        assert!(!d.parent().unwrap().join("evil.js").exists());
    }

    #[test]
    fn reading_is_limited_by_what_arrives_not_by_what_the_archive_claims() {
        // More data than the limit: refused.
        let mut big = std::io::repeat(b'a').take(10_000);
        assert!(read_limited(&mut big, 4096).unwrap().is_none());
        let mut ok = std::io::repeat(b'a').take(4096);
        assert_eq!(read_limited(&mut ok, 4096).unwrap().unwrap().len(), 4096);

        // An archive whose entry claims 10 bytes but holds 100: the claimed
        // size is patched into the headers (stored, so the content stays).
        let d = tmp("lie");
        let z = d.join("lie.zip");
        let f = std::fs::File::create(&z).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        w.start_file("mixxx/res/controllers/Lie.midi.xml", o)
            .unwrap();
        w.write_all(&[b'a'; 100]).unwrap();
        w.finish().unwrap();
        let mut bytes = std::fs::read(&z).unwrap();
        let (from, to) = ([100u8, 0, 0, 0], [10u8, 0, 0, 0]);
        let mut patched = 0;
        for i in 0..bytes.len() - 4 {
            if bytes[i..i + 4] == from {
                bytes[i..i + 4].copy_from_slice(&to);
                patched += 1;
            }
        }
        assert!(patched >= 2, "local header and central directory");
        std::fs::write(&z, &bytes).unwrap();
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        // Never more than the limit ends up on disk; a lying archive is an error or empty.
        let r = extract_with_limits(
            &z,
            &out,
            Limits {
                file: 50,
                total: 1000,
                files: 10,
            },
        );
        let size = std::fs::metadata(out.join("Lie.midi.xml"))
            .map(|m| m.len())
            .unwrap_or(0);
        assert!(size <= 50, "{size} bytes written, result {r:?}");
    }

    #[test]
    fn total_size_and_number_of_files_are_limited() {
        let d = tmp("limits");
        let z = d.join("a.zip");
        let body = "x".repeat(600);
        make_zip(
            &z,
            &[
                ("m/res/controllers/A.js", &body),
                ("m/res/controllers/B.js", &body),
                ("m/res/controllers/C.js", &body),
            ],
        );
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let few = Limits {
            file: 1000,
            total: 1000,
            files: 10,
        };
        assert!(
            extract_with_limits(&z, &out, few).is_err(),
            "total 1800 > 1000"
        );
        let many = Limits {
            file: 1000,
            total: 10_000,
            files: 2,
        };
        assert!(extract_with_limits(&z, &out, many).is_err(), "3 files > 2");
        let fine = Limits {
            file: 1000,
            total: 10_000,
            files: 10,
        };
        assert_eq!(extract_with_limits(&z, &out, fine).unwrap(), 3);
        // A single file over its limit is skipped, the others are unpacked.
        let out2 = d.join("out2");
        std::fs::create_dir_all(&out2).unwrap();
        make_zip(
            &z,
            &[
                ("m/res/controllers/Small.js", "ok"),
                ("m/res/controllers/Big.js", &"y".repeat(5000)),
            ],
        );
        let tight = Limits {
            file: 1000,
            total: 10_000,
            files: 10,
        };
        assert_eq!(extract_with_limits(&z, &out2, tight).unwrap(), 1);
        assert!(out2.join("Small.js").is_file() && !out2.join("Big.js").exists());
    }

    #[test]
    fn paths_and_tags_are_checked() {
        assert!(is_safe(Path::new("a/b.js")));
        assert!(!is_safe(Path::new("../a.js")));
        assert!(!is_safe(Path::new("/etc/a.js")));
        assert!(!is_safe(Path::new("C:/a.js")));
        assert!(!is_safe(Path::new("")));
        assert!(valid_tag("2.5.0") && valid_tag("release-2.4.1"));
        assert!(!valid_tag("") && !valid_tag("../x") && !valid_tag("a b") && !valid_tag("a/b"));
        assert_eq!(
            zip_url("2.5.0"),
            "https://github.com/mixxxdj/mixxx/archive/refs/tags/2.5.0.zip"
        );
    }

    #[test]
    fn updating_shows_only_new_and_changed_mappings() {
        let d = tmp("scan");
        let xml = |name: &str| {
            format!(
                "<MixxxControllerPreset><info><name>{name}</name></info><controller id=\"{name}\"><controls>\
<control><group>[Channel1]</group><key>play</key><status>0x90</status><midino>1</midino><options><normal/></options></control>\
</controls></controller></MixxxControllerPreset>"
            )
        };
        std::fs::write(d.join("A.midi.xml"), xml("A")).unwrap();
        std::fs::write(d.join("B.midi.xml"), xml("B")).unwrap();
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        let first = scan(&d, &BTreeMap::new(), true);
        assert_eq!(first.len(), 2);
        assert!(first.iter().all(|c| c.changed));
        assert!(
            first[0].summary.contains("supported natively"),
            "{}",
            first[0].summary
        );
        // Taken over; nothing changed: nothing offered.
        let taken: BTreeMap<String, String> = first
            .iter()
            .map(|c| (c.file.clone(), c.hash.clone()))
            .collect();
        assert!(scan(&d, &taken, true).iter().all(|c| !c.changed));
        // B changes in a new release: only B is offered again.
        std::fs::write(d.join("B.midi.xml"), xml("B2")).unwrap();
        let again = scan(&d, &taken, true);
        let changed: Vec<&str> = again
            .iter()
            .filter(|c| c.changed)
            .map(|c| c.file.as_str())
            .collect();
        assert_eq!(changed, vec!["B.midi.xml"]);
    }
}
