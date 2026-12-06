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
pub fn extract_controllers(zip_path: &Path, dest: &Path) -> Result<usize, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut n = 0;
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
        if !matches!(ext, "xml" | "js") || entry.size() > 4 * 1024 * 1024 {
            continue;
        }
        let out = dest.join(rel);
        if !out.starts_with(dest) {
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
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
