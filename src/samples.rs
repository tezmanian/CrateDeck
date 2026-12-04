//! Sample folders and the sample list (name, duration, beats/BPM, category,
//! use in banks).
//!
//! Categories and analysis results live in a small index
//! (`<data>/samples.toml`), never in the audio files. Folders are scanned on a
//! background thread and watched with `notify`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::app::CrateDeckApp;
use crate::config;
use crate::sampler::{beats_from_name, beats_from_tempo, Bank};
use crate::workers::WorkerMsg;

/// Built-in categories (free text is allowed too).
pub const CATEGORIES: [&str; 6] = ["Horn", "Vocal", "FX", "Drums", "Loop", "Sonstiges"];

/// Default sample folder.
pub fn default_dir() -> PathBuf {
    config::data_dir().join("samples")
}

/// What the index knows about one file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SampleMeta {
    /// Category ("" = none yet).
    pub category: String,
    /// Duration in seconds.
    pub duration: f64,
    /// Length in beats (name or analysis).
    pub beats: Option<f32>,
    /// Tempo (name or analysis).
    pub bpm: Option<f32>,
    /// File size when analysed (re-analyse when it changes).
    pub size: u64,
}

/// The index file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SampleIndex {
    /// Extra categories added by the user.
    pub categories: Vec<String>,
    /// Per file (absolute path as string).
    pub files: BTreeMap<String, SampleMeta>,
}

impl SampleIndex {
    fn path() -> PathBuf {
        config::data_dir().join("samples.toml")
    }

    /// Load (empty if missing or unreadable).
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Save.
    pub fn save(&self) {
        if let Ok(t) = toml::to_string_pretty(self) {
            let _ = std::fs::create_dir_all(config::data_dir());
            let _ = std::fs::write(Self::path(), t);
        }
    }

    /// All categories (built-in first).
    pub fn all_categories(&self) -> Vec<String> {
        let mut v: Vec<String> = CATEGORIES.iter().map(|s| s.to_string()).collect();
        for c in &self.categories {
            if !v.contains(c) {
                v.push(c.clone());
            }
        }
        v
    }
}

/// A row of the sample list.
#[derive(Debug, Clone, PartialEq)]
pub struct SampleInfo {
    /// File.
    pub path: PathBuf,
    /// File name without extension.
    pub name: String,
    /// Analysis / category.
    pub meta: SampleMeta,
    /// In how many bank slots the file is used.
    pub used_in: usize,
}

/// Tempo from a file name ("loop 126bpm", "128 BPM").
pub fn bpm_from_name(name: &str) -> Option<f32> {
    let lower = name.to_lowercase();
    let b = lower.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let rest = lower[i..].trim_start_matches([' ', '_', '-']);
            if rest.starts_with("bpm") {
                let v: f32 = lower[s..i].parse().ok()?;
                return (40.0..=250.0).contains(&v).then_some(v);
            }
            continue;
        }
        i += 1;
    }
    None
}

/// Audio files below the folders (recursive).
pub fn list_files(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = folders.to_vec();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if library::scan::is_audio_file(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Analyse one file: duration, beats and BPM (name first, then analysis
/// for files up to 60 s).
pub fn analyse(path: &Path, size: u64, category: String) -> SampleMeta {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut m = SampleMeta {
        category,
        size,
        beats: beats_from_name(&name),
        bpm: bpm_from_name(&name),
        ..Default::default()
    };
    if let Ok((samples, sr)) = core_audio::track::decode_native(path, None) {
        let secs = samples.len() as f64 / 2.0 / sr.max(1) as f64;
        m.duration = secs;
        if (m.beats.is_none() || m.bpm.is_none()) && (1.0..=60.0).contains(&secs) {
            let mono = analysis::downmix_stereo(&samples);
            let r = analysis::analyze_mono(&mono, sr, &analysis::BpmOptions::default());
            if r.bpm > 0.0 {
                if m.bpm.is_none() {
                    m.bpm = Some(r.bpm as f32);
                }
                if m.beats.is_none() {
                    m.beats = beats_from_tempo(secs, r.bpm);
                }
            }
        }
        if m.bpm.is_none() {
            if let Some(b) = m.beats {
                if secs > 0.0 {
                    m.bpm = Some((b as f64 * 60.0 / secs) as f32);
                }
            }
        }
    }
    m
}

/// Background scan: reuse index entries with an unchanged size, analyse new
/// or changed files.
pub fn spawn_scan(
    folders: Vec<PathBuf>,
    index: SampleIndex,
    tx: crossbeam_channel::Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-sample-scan".into())
        .spawn(move || {
            let mut out = Vec::new();
            for p in list_files(&folders) {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                let key = p.to_string_lossy().to_string();
                let meta = match index.files.get(&key) {
                    Some(m) if m.size == size && m.duration > 0.0 => m.clone(),
                    old => analyse(
                        &p,
                        size,
                        old.map(|m| m.category.clone()).unwrap_or_default(),
                    ),
                };
                out.push((p, meta));
            }
            let _ = tx.send(WorkerMsg::SamplesScanned(out));
            ctx.request_repaint();
        });
}

/// Watch the sample folders; any change triggers a rescan.
pub fn watch(
    folders: &[PathBuf],
    tx: crossbeam_channel::Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) -> Option<notify::RecommendedWatcher> {
    use notify::{EventKind, RecursiveMode, Watcher};
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(
                ev.kind,
                EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)
            ) && ev.paths.iter().any(|p| library::scan::is_audio_file(p))
            {
                let _ = tx.send(WorkerMsg::SamplesChanged);
                ctx.request_repaint();
            }
        }
    })
    .ok()?;
    for f in folders {
        if f.is_dir() {
            let _ = w.watch(f, RecursiveMode::Recursive);
        }
    }
    Some(w)
}

/// Sort columns of the sample list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SampleSort {
    /// Name.
    #[default]
    Name,
    /// Duration.
    Duration,
    /// Beats.
    Beats,
    /// BPM.
    Bpm,
    /// Category.
    Category,
    /// Use in banks.
    Used,
}

/// GUI state of the sample list.
#[derive(Default)]
pub struct SamplesUi {
    /// Index (categories, analysis).
    pub index: SampleIndex,
    /// All samples found.
    pub list: Vec<SampleInfo>,
    /// Scan running.
    pub scanning: bool,
    /// A change arrived during a scan.
    pub rescan_pending: bool,
    /// Folder watcher.
    pub watcher: Option<notify::RecommendedWatcher>,
    /// Sort column and direction.
    pub sort: (SampleSort, bool),
    /// Selected sample.
    pub selected: Option<PathBuf>,
    /// Sample being previewed.
    pub preview: Option<PathBuf>,
    /// New category being typed.
    pub new_category: String,
    /// The sample list is shown instead of the tracks.
    pub show: bool,
    /// Search text of the sample list.
    pub query: String,
}

/// Count how often each file is used in all banks.
pub fn usage_counts() -> BTreeMap<PathBuf, usize> {
    let dir = Bank::dir();
    let mut m = BTreeMap::new();
    for name in Bank::list_in(&dir) {
        if let Ok(b) = Bank::load_from(&dir, &name) {
            for s in b.slots.iter().filter_map(|s| s.path.clone()) {
                *m.entry(s).or_insert(0) += 1;
            }
        }
    }
    m
}

/// Filter and sort for display.
pub fn view(list: &[SampleInfo], query: &str, sort: (SampleSort, bool)) -> Vec<usize> {
    let q: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    let mut idx: Vec<usize> = (0..list.len())
        .filter(|&i| {
            let s = &list[i];
            let hay = format!("{} {}", s.name, s.meta.category).to_lowercase();
            q.iter().all(|w| hay.contains(w))
        })
        .collect();
    let key = |i: &usize| -> (f64, String) {
        let s = &list[*i];
        match sort.0 {
            SampleSort::Name => (0.0, s.name.to_lowercase()),
            SampleSort::Duration => (s.meta.duration, String::new()),
            SampleSort::Beats => (s.meta.beats.unwrap_or(0.0) as f64, String::new()),
            SampleSort::Bpm => (s.meta.bpm.unwrap_or(0.0) as f64, String::new()),
            SampleSort::Category => (0.0, s.meta.category.to_lowercase()),
            SampleSort::Used => (s.used_in as f64, String::new()),
        }
    };
    idx.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.total_cmp(&kb.0).then(ka.1.cmp(&kb.1))
    });
    if !sort.1 {
        idx.reverse();
    }
    idx
}

impl CrateDeckApp {
    /// Sample folders: the default one plus the configured extras.
    pub fn sample_folders(&self) -> Vec<PathBuf> {
        let mut v = vec![default_dir()];
        for f in &self.cfg.sample_folders {
            if !v.contains(f) {
                v.push(f.clone());
            }
        }
        v
    }

    /// Start (or queue) a scan of the sample folders.
    pub fn samples_rescan(&mut self) {
        if self.samples.scanning {
            self.samples.rescan_pending = true;
            return;
        }
        self.samples.scanning = true;
        let _ = std::fs::create_dir_all(default_dir());
        spawn_scan(
            self.sample_folders(),
            self.samples.index.clone(),
            self.tx.clone(),
            self.egui_ctx.clone(),
        );
    }

    /// (Re)start the folder watcher and scan.
    pub fn samples_restart(&mut self) {
        let _ = std::fs::create_dir_all(default_dir());
        self.samples.watcher = watch(
            &self.sample_folders(),
            self.tx.clone(),
            self.egui_ctx.clone(),
        );
        self.samples_rescan();
    }

    /// A scan finished.
    pub fn samples_scanned(&mut self, found: Vec<(PathBuf, SampleMeta)>) {
        self.samples.scanning = false;
        let used = usage_counts();
        let mut files = BTreeMap::new();
        self.samples.list = found
            .into_iter()
            .map(|(p, meta)| {
                files.insert(p.to_string_lossy().to_string(), meta.clone());
                SampleInfo {
                    name: p
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    used_in: used.get(&p).copied().unwrap_or(0),
                    path: p,
                    meta,
                }
            })
            .collect();
        if self.samples.index.files != files {
            self.samples.index.files = files;
            if !self.demo_mode {
                self.samples.index.save();
            }
        }
        if std::mem::take(&mut self.samples.rescan_pending) {
            self.samples_rescan();
        }
    }

    /// Set the category of a sample.
    pub fn sample_set_category(&mut self, path: &Path, cat: &str) {
        let key = path.to_string_lossy().to_string();
        if let Some(m) = self.samples.index.files.get_mut(&key) {
            m.category = cat.to_string();
        }
        if let Some(s) = self.samples.list.iter_mut().find(|s| s.path == path) {
            s.meta.category = cat.to_string();
        }
        if !cat.is_empty() && !self.samples.index.all_categories().iter().any(|c| c == cat) {
            self.samples.index.categories.push(cat.to_string());
        }
        if !self.demo_mode {
            self.samples.index.save();
        }
    }

    /// Recount bank usage (after bank changes).
    pub fn samples_recount(&mut self) {
        let used = usage_counts();
        for s in &mut self.samples.list {
            s.used_in = used.get(&s.path).copied().unwrap_or(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_from_names() {
        assert_eq!(
            bpm_from_name("Rec 2026-12-04 15-42 126bpm 8beats"),
            Some(126.0)
        );
        assert_eq!(bpm_from_name("loop_128_BPM"), Some(128.0));
        assert_eq!(bpm_from_name("horn 4 beats"), None);
        assert_eq!(bpm_from_name("x 999bpm"), None);
    }

    #[test]
    fn list_filters_and_sorts() {
        let mk = |n: &str, d: f64, c: &str| SampleInfo {
            path: PathBuf::from(format!("/s/{n}.wav")),
            name: n.into(),
            meta: SampleMeta {
                duration: d,
                category: c.into(),
                ..Default::default()
            },
            used_in: 0,
        };
        let list = vec![
            mk("Horn", 2.0, "Horn"),
            mk("Clap", 0.5, "Drums"),
            mk("Air horn", 3.0, "Horn"),
        ];
        let v = view(&list, "horn", (SampleSort::Name, true));
        assert_eq!(v, vec![2, 0]);
        let v = view(&list, "", (SampleSort::Duration, false));
        assert_eq!(v, vec![2, 0, 1]);
        let v = view(&list, "drums", (SampleSort::Name, true));
        assert_eq!(v, vec![1]);
    }

    #[test]
    fn index_roundtrip() {
        let mut ix = SampleIndex::default();
        ix.categories.push("Sirene".into());
        ix.files.insert(
            "/s/a.wav".into(),
            SampleMeta {
                category: "Horn".into(),
                duration: 1.5,
                beats: Some(4.0),
                bpm: Some(126.0),
                size: 10,
            },
        );
        let t = toml::to_string_pretty(&ix).unwrap();
        let back: SampleIndex = toml::from_str(&t).unwrap();
        assert_eq!(back, ix);
        assert!(back.all_categories().contains(&"Sirene".to_string()));
    }
}
