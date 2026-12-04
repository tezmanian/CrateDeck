//! Sampler banks (TOML) and sample loading for the GUI side.
//!
//! A bank lists 16 slots with a *reference* to an audio file (never a copy),
//! the play mode, sync, length in beats, volume, colour and name. Banks are
//! stored as `<data>/samplers/<name>.toml`. Samples are decoded and resampled
//! on a background thread and handed to the engine as `Arc<SampleBuffer>`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_audio::params::{SampleMode, SAMPLER_SLOTS};
use core_audio::sampler::{SampleBuffer, MAX_SAMPLE_SECONDS};
use core_audio::Command;
use serde::{Deserialize, Serialize};

use crate::app::CrateDeckApp;
use crate::config;
use crate::i18n::tr;
use crate::workers::WorkerMsg;

/// Beat lengths offered for loops.
pub const BEAT_CHOICES: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];

/// Play mode as stored in the bank file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Plays once completely.
    #[default]
    OneShot,
    /// Plays while held.
    Gate,
    /// Loops until pressed again.
    Loop,
}

impl Mode {
    /// Engine mode.
    pub fn engine(self) -> SampleMode {
        match self {
            Mode::OneShot => SampleMode::OneShot,
            Mode::Gate => SampleMode::Gate,
            Mode::Loop => SampleMode::Loop,
        }
    }

    /// Short label (same in all languages).
    pub fn label(self) -> &'static str {
        match self {
            Mode::OneShot => "One-Shot",
            Mode::Gate => "Gate",
            Mode::Loop => "Loop",
        }
    }

    /// Tiny symbol for the pad.
    pub fn symbol(self) -> &'static str {
        match self {
            Mode::OneShot => "1×",
            Mode::Gate => "GATE",
            Mode::Loop => "LOOP",
        }
    }
}

/// One slot of a bank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlotDef {
    /// Audio file (referenced, not copied). `None` = empty slot.
    pub path: Option<PathBuf>,
    /// Optional part of the file in seconds (e.g. a loop taken from a deck).
    pub start_sec: Option<f64>,
    /// End of that part in seconds.
    pub end_sec: Option<f64>,
    /// Display name.
    pub name: String,
    /// Play mode.
    pub mode: Mode,
    /// Stretch loops to the master tempo.
    pub sync: bool,
    /// Length in beats.
    pub beats: f32,
    /// Volume 0..1.
    pub volume: f32,
    /// Pad colour 0xRRGGBB.
    pub color: u32,
    /// Fade-in at the start in milliseconds (slot editor).
    pub fade_in_ms: f32,
    /// Fade-out at the end in milliseconds.
    pub fade_out_ms: f32,
    /// Gain in dB applied when loading (the file is not changed).
    pub gain_db: f32,
}

impl Default for SlotDef {
    fn default() -> Self {
        Self {
            path: None,
            start_sec: None,
            end_sec: None,
            name: String::new(),
            mode: Mode::OneShot,
            sync: false,
            beats: 4.0,
            volume: 1.0,
            color: 0x26_A69A,
            fade_in_ms: 0.0,
            fade_out_ms: 0.0,
            gain_db: 0.0,
        }
    }
}

/// A sampler bank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bank {
    /// Name (also the file name).
    pub name: String,
    /// 16 slots.
    pub slots: Vec<SlotDef>,
}

impl Default for Bank {
    fn default() -> Self {
        Self {
            name: "Default".into(),
            slots: vec![SlotDef::default(); SAMPLER_SLOTS],
        }
    }
}

impl Bank {
    /// Folder with the bank files.
    pub fn dir() -> PathBuf {
        config::data_dir().join("samplers")
    }

    /// File of a bank name in `dir`.
    pub fn file_in(dir: &Path, name: &str) -> PathBuf {
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " -_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        dir.join(format!("{}.toml", safe.trim()))
    }

    /// Save into `dir`.
    pub fn save_in(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::file_in(dir, &self.name), text).map_err(|e| e.to_string())
    }

    /// Load a bank by name from `dir`; always 16 slots.
    pub fn load_from(dir: &Path, name: &str) -> Result<Bank, String> {
        let text = std::fs::read_to_string(Self::file_in(dir, name)).map_err(|e| e.to_string())?;
        let mut b: Bank = toml::from_str(&text).map_err(|e| e.to_string())?;
        b.slots.resize(SAMPLER_SLOTS, SlotDef::default());
        b.slots.truncate(SAMPLER_SLOTS);
        if b.name.is_empty() {
            b.name = name.to_string();
        }
        Ok(b)
    }

    /// Swap two slots.
    pub fn swap_slots(&mut self, a: usize, b: usize) {
        if a < self.slots.len() && b < self.slots.len() {
            self.slots.swap(a, b);
        }
    }

    /// Copy slot `from` onto slot `to`.
    pub fn copy_slot(&mut self, from: usize, to: usize) {
        if from < self.slots.len() && to < self.slots.len() {
            self.slots[to] = self.slots[from].clone();
        }
    }

    /// Names of all banks in `dir`, sorted.
    pub fn list_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        (p.extension().is_some_and(|x| x == "toml"))
                            .then(|| p.file_stem().map(|s| s.to_string_lossy().to_string()))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

/// Length in beats from a file name ("Horn 4 beats", "loop_8bars",
/// "drums-2bar", "16beat"). Bars count as 4 beats.
pub fn beats_from_name(name: &str) -> Option<f32> {
    let lower = name.to_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let n: f32 = lower[start..i].parse().ok()?;
            let rest = lower[i..].trim_start_matches([' ', '_', '-']);
            let beats = if rest.starts_with("beat") {
                n
            } else if rest.starts_with("bar") || rest.starts_with("takt") {
                n * 4.0
            } else {
                continue;
            };
            return BEAT_CHOICES.contains(&beats).then_some(beats);
        }
        i += 1;
    }
    None
}

/// Nearest offered beat length for a sample of `secs` at `bpm`.
pub fn beats_from_tempo(secs: f64, bpm: f64) -> Option<f32> {
    if bpm <= 0.0 || secs <= 0.0 {
        return None;
    }
    let b = secs * bpm / 60.0;
    BEAT_CHOICES
        .iter()
        .copied()
        .min_by(|x, y| {
            ((*x as f64) - b)
                .abs()
                .total_cmp(&(((*y as f64) - b).abs()))
        })
        .filter(|x| ((*x as f64) - b).abs() / b < 0.15)
}

/// Background job: decode, cut, resample and check one sample.
pub fn spawn_sample_load(
    slot: usize,
    gen: u64,
    def: SlotDef,
    sample_rate: u32,
    tx: crossbeam_channel::Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-sample".into())
        .spawn(move || {
            let msg = match load_sample(&def, sample_rate) {
                Ok((buf, guess)) => WorkerMsg::SampleReady {
                    slot,
                    gen,
                    buffer: Arc::new(buf),
                    beats_guess: guess,
                },
                Err(error) => WorkerMsg::SampleFailed { slot, gen, error },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
}

fn load_sample(def: &SlotDef, sr: u32) -> Result<(SampleBuffer, Option<f32>), String> {
    let path = def.path.as_ref().ok_or("no file")?;
    if !path.is_file() {
        return Err(tf!("Datei fehlt: {}", "File missing: {}", path.display()));
    }
    let t = core_audio::track::load_track(0, path, sr, None).map_err(|e| e.to_string())?;
    let mut samples = t.samples;
    // Optional region (loop taken from a deck).
    if let (Some(a), Some(b)) = (def.start_sec, def.end_sec) {
        let frames = samples.len() / 2;
        let i0 = ((a * sr as f64) as usize).min(frames);
        let i1 = ((b * sr as f64) as usize).clamp(i0, frames);
        samples = samples[i0 * 2..i1 * 2].to_vec();
    }
    shape(
        &mut samples,
        sr,
        def.gain_db,
        def.fade_in_ms,
        def.fade_out_ms,
    );
    let secs = samples.len() as f64 / 2.0 / sr as f64;
    if secs > MAX_SAMPLE_SECONDS {
        return Err(tf!(
            "Sample zu lang ({:.0} s) – höchstens {:.0} s",
            "Sample too long ({:.0} s) – at most {:.0} s",
            secs,
            MAX_SAMPLE_SECONDS
        ));
    }
    if samples.is_empty() {
        return Err(tr("Sample ist leer").into());
    }
    // Length in beats: file name, else tempo analysis.
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let guess = beats_from_name(&name).or_else(|| {
        if secs < 1.0 {
            return None;
        }
        let mono = analysis::downmix_stereo(&samples);
        let r = analysis::analyze_mono(&mono, sr, &analysis::BpmOptions::default());
        beats_from_tempo(secs, r.bpm)
    });
    Ok((SampleBuffer { id: 0, samples }, guess))
}

/// GUI state of the sampler.
#[derive(Debug, Default)]
pub struct SamplerUi {
    /// Current bank.
    pub bank: Bank,
    /// Shown page (0: slots 1–8, 1: slots 9–16).
    pub page: usize,
    /// Per slot: why it is empty although the bank names a file.
    pub problem: Vec<Option<String>>,
    /// Per slot: loading in progress.
    pub loading: Vec<bool>,
    /// Request generation per slot (late results are ignored).
    pub gen: Vec<u64>,
    /// Pads held with the mouse (for gate release).
    pub held: Vec<bool>,
    /// A new file was chosen (take the guessed beat length).
    pub fresh: Vec<bool>,
    /// New bank name being typed.
    pub new_bank: Option<String>,
    /// The bank manager window is open.
    pub banks_open: bool,
    /// Bank being renamed (old name, text).
    pub rename_bank: Option<(String, String)>,
    /// Bank waiting for delete confirmation.
    pub confirm_delete: Option<String>,
    /// Slot editor.
    pub editor: Option<EditorState>,
    /// Screen areas of the pads drawn in the last frame (file drops).
    pub pad_rects: Vec<(usize, eframe::egui::Rect)>,
}

impl SamplerUi {
    /// Empty state for a bank.
    pub fn new(bank: Bank) -> Self {
        Self {
            bank,
            page: 0,
            problem: vec![None; SAMPLER_SLOTS],
            loading: vec![false; SAMPLER_SLOTS],
            gen: vec![0; SAMPLER_SLOTS],
            held: vec![false; SAMPLER_SLOTS],
            fresh: vec![false; SAMPLER_SLOTS],
            new_bank: None,
            banks_open: false,
            rename_bank: None,
            confirm_delete: None,
            editor: None,
            pad_rects: Vec::new(),
        }
    }
}

impl CrateDeckApp {
    /// Push the settings of a slot (mode, sync, beats, volume) to the engine.
    pub fn sampler_apply_params(&self, slot: usize) {
        let Some(def) = self.sampler.bank.slots.get(slot) else {
            return;
        };
        let p = &self.engine.shared.sampler.slots[slot];
        p.mode.set(def.mode.engine() as u32);
        p.sync.set(def.sync);
        p.beats.set(def.beats);
        p.volume.set(def.volume.clamp(0.0, 1.0));
    }

    /// (Re)load the audio of a slot from its definition.
    pub fn sampler_reload(&mut self, slot: usize, ctx: &eframe::egui::Context) {
        self.sampler_apply_params(slot);
        let def = self.sampler.bank.slots[slot].clone();
        self.sampler.gen[slot] += 1;
        self.sampler.problem[slot] = None;
        if def.path.is_none() {
            self.sampler.loading[slot] = false;
            self.engine
                .send(Command::SamplerLoad { slot, buffer: None });
            return;
        }
        self.sampler.loading[slot] = true;
        spawn_sample_load(
            slot,
            self.sampler.gen[slot],
            def,
            self.engine.sample_rate(),
            self.tx.clone(),
            ctx.clone(),
        );
    }

    /// Load all slots of the current bank.
    pub fn sampler_reload_all(&mut self, ctx: &eframe::egui::Context) {
        for k in 0..SAMPLER_SLOTS {
            self.sampler_reload(k, ctx);
        }
    }

    /// Put a file into a slot (keeps mode/volume, takes name and beats).
    pub fn sampler_set_file(
        &mut self,
        slot: usize,
        path: PathBuf,
        region: Option<(f64, f64)>,
        name: Option<String>,
        ctx: &eframe::egui::Context,
    ) {
        let def = &mut self.sampler.bank.slots[slot];
        def.name = name.unwrap_or_else(|| {
            path.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default()
        });
        def.path = Some(path);
        def.start_sec = region.map(|r| r.0);
        def.end_sec = region.map(|r| r.1);
        if region.is_some() {
            def.mode = Mode::Loop;
            def.sync = true;
        }
        self.sampler.fresh[slot] = region.is_none();
        self.sampler_reload(slot, ctx);
        self.sampler_save();
    }

    /// Ask for a file and load it into a slot.
    pub fn sampler_pick_file(&mut self, slot: usize, ctx: &eframe::egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title(tr("Sample laden"))
            .add_filter(
                "Audio",
                &[
                    "wav", "mp3", "flac", "aif", "aiff", "ogg", "m4a", "mp4", "aac",
                ],
            )
            .pick_file()
        {
            self.sampler_set_file(slot, path, None, None, ctx);
        }
    }

    /// Load a library track into a slot.
    pub fn sampler_set_track(
        &mut self,
        slot: usize,
        id: library::TrackId,
        ctx: &eframe::egui::Context,
    ) -> Result<(), String> {
        let t = self
            .library
            .get(id)
            .ok_or_else(|| tf!("Track {id} nicht gefunden", "Track {id} not found"))?;
        let (path, name) = (t.path.clone(), t.display_name());
        self.sampler_set_file(slot, path, None, Some(name), ctx);
        Ok(())
    }

    /// The active loop of a deck becomes a (synced) loop sample.
    pub fn sampler_from_deck(
        &mut self,
        slot: usize,
        d: usize,
        ctx: &eframe::egui::Context,
    ) -> Result<(), String> {
        let st = &self.engine.shared.deck_status[d];
        if !st.loop_active.get() {
            return Err(tr("Auf diesem Deck läuft kein Loop").into());
        }
        let (a, b) = (st.loop_in.get(), st.loop_out.get());
        let l = self.decks[d]
            .loaded
            .as_ref()
            .ok_or_else(|| tr("Kein Track geladen").to_string())?;
        let path = self
            .library
            .get(l.id)
            .map(|t| t.path.clone())
            .ok_or_else(|| tr("Nur für Tracks aus der Bibliothek").to_string())?;
        let beats = if l.bpm > 0.0 {
            beats_from_tempo(b - a, l.bpm)
        } else {
            None
        };
        let name = format!("{} ({:.1} s)", l.title, b - a);
        self.sampler_set_file(slot, path, Some((a, b)), Some(name), ctx);
        if let Some(bt) = beats {
            self.sampler.bank.slots[slot].beats = bt;
            self.sampler_apply_params(slot);
        }
        Ok(())
    }

    /// Empty a slot.
    pub fn sampler_clear(&mut self, slot: usize, ctx: &eframe::egui::Context) {
        self.sampler.bank.slots[slot] = SlotDef::default();
        self.sampler_reload(slot, ctx);
        self.sampler_save();
    }

    /// Save the current bank (not in demo mode).
    pub fn sampler_save(&mut self) {
        if self.demo_mode {
            return;
        }
        if let Err(e) = self.sampler.bank.save_in(&Bank::dir()) {
            self.set_status(
                tf!(
                    "Sampler-Bank nicht gespeichert: {e}",
                    "Sampler bank not saved: {e}"
                ),
                true,
            );
        }
        self.cfg.sampler_bank = self.sampler.bank.name.clone();
    }

    /// Switch to another bank (creates it if it doesn't exist yet).
    pub fn sampler_switch_bank(&mut self, name: &str, ctx: &eframe::egui::Context) {
        self.engine.send(Command::SamplerStopAll);
        let bank = Bank::load_from(&Bank::dir(), name).unwrap_or_else(|_| Bank {
            name: name.to_string(),
            ..Default::default()
        });
        self.sampler = SamplerUi::new(bank);
        self.sampler_reload_all(ctx);
        self.sampler_save();
    }

    /// Handle a finished sample load.
    pub fn sampler_loaded(
        &mut self,
        slot: usize,
        gen: u64,
        result: Result<(Arc<SampleBuffer>, Option<f32>), String>,
    ) {
        if slot >= SAMPLER_SLOTS || self.sampler.gen[slot] != gen {
            return;
        }
        self.sampler.loading[slot] = false;
        match result {
            Ok((buffer, guess)) => {
                // Guessed length only for a newly chosen file (keeps manual settings).
                if let (Some(b), true) = (guess, self.sampler.fresh[slot]) {
                    self.sampler.bank.slots[slot].beats = b;
                    self.sampler_apply_params(slot);
                    self.sampler_save();
                }
                self.sampler.fresh[slot] = false;
                self.engine.send(Command::SamplerLoad {
                    slot,
                    buffer: Some(buffer),
                });
            }
            Err(e) => {
                self.engine
                    .send(Command::SamplerLoad { slot, buffer: None });
                let name = self.sampler.bank.slots[slot].name.clone();
                self.set_status(tf!("Sampler {}: {e}", "Sampler {}: {e}", slot + 1), true);
                self.sampler.problem[slot] = Some(if name.is_empty() {
                    e
                } else {
                    format!("{name}: {e}")
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_roundtrip_keeps_settings() {
        let dir = std::env::temp_dir().join(format!("cratedeck_bank_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut b = Bank {
            name: "Hochzeit".into(),
            ..Default::default()
        };
        b.slots[0] = SlotDef {
            path: Some(PathBuf::from("/samples/horn.wav")),
            name: "Horn".into(),
            mode: Mode::OneShot,
            volume: 0.7,
            color: 0xE5_3935,
            ..Default::default()
        };
        b.slots[9] = SlotDef {
            path: Some(PathBuf::from("/samples/drums 4 beats.flac")),
            start_sec: Some(1.5),
            end_sec: Some(3.5),
            name: "Drums".into(),
            mode: Mode::Loop,
            sync: true,
            beats: 4.0,
            volume: 0.9,
            color: 0x43_A047,
            fade_in_ms: 5.0,
            fade_out_ms: 50.0,
            gain_db: -3.0,
        };
        b.save_in(&dir).unwrap();
        let back = Bank::load_from(&dir, "Hochzeit").unwrap();
        assert_eq!(back, b);
        assert_eq!(Bank::list_in(&dir), vec!["Hochzeit".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_gives_an_empty_slot_not_an_error() {
        let def = SlotDef {
            path: Some(PathBuf::from("/definitely/missing/sample.wav")),
            ..Default::default()
        };
        let err = load_sample(&def, 48_000).unwrap_err();
        assert!(err.contains("sample.wav"), "{err}");
        // Old bank file with fewer slots and unknown fields still loads.
        let dir = std::env::temp_dir().join(format!("cratedeck_bank_old_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Club.toml"),
            "name = \"Club\"\n[[slots]]\nname = \"Air horn\"\nmode = \"gate\"\n",
        )
        .unwrap();
        let b = Bank::load_from(&dir, "Club").unwrap();
        assert_eq!(b.slots.len(), SAMPLER_SLOTS);
        assert_eq!(b.slots[0].mode, Mode::Gate);
        assert_eq!(b.slots[0].path, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swap_and_copy_slots() {
        let mut b = Bank::default();
        b.slots[0].name = "Horn".into();
        b.slots[3].name = "Clap".into();
        b.swap_slots(0, 3);
        assert_eq!(
            (b.slots[0].name.as_str(), b.slots[3].name.as_str()),
            ("Clap", "Horn")
        );
        b.copy_slot(3, 7);
        assert_eq!(b.slots[7].name, "Horn");
        assert_eq!(b.slots[3].name, "Horn");
        b.swap_slots(0, 99); // out of range: ignored
        assert_eq!(b.slots[0].name, "Clap");
    }

    #[test]
    fn beats_from_names_and_tempo() {
        assert_eq!(beats_from_name("Drum Loop 4 beats"), Some(4.0));
        assert_eq!(beats_from_name("perc_2bar_126"), Some(8.0));
        assert_eq!(beats_from_name("horn-16beat"), Some(16.0));
        assert_eq!(beats_from_name("vocal 126 bpm"), None);
        assert_eq!(beats_from_name("3 beats"), None);
        // 2 s at 120 BPM = 4 beats.
        assert_eq!(beats_from_tempo(2.0, 120.0), Some(4.0));
        assert_eq!(beats_from_tempo(1.37, 120.0), None);
    }
}

/// Gain and linear fades applied to a decoded sample (in memory only).
pub fn shape(samples: &mut [f32], sr: u32, gain_db: f32, fade_in_ms: f32, fade_out_ms: f32) {
    let frames = samples.len() / 2;
    let g = 10f32.powf(gain_db / 20.0);
    let fi = ((fade_in_ms.max(0.0) / 1000.0 * sr as f32) as usize).min(frames);
    let fo = ((fade_out_ms.max(0.0) / 1000.0 * sr as f32) as usize).min(frames);
    for i in 0..frames {
        let mut w = g;
        if i < fi {
            w *= i as f32 / fi as f32;
        }
        let from_end = frames - 1 - i;
        if from_end < fo {
            w *= from_end as f32 / fo as f32;
        }
        samples[2 * i] *= w;
        samples[2 * i + 1] *= w;
    }
}

/// Peak (0..1) of interleaved samples, for "Normalise".
pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

#[cfg(test)]
mod editor_tests {
    use super::*;

    fn write_wav(path: &std::path::Path, frames: usize, sr: u32) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: sr,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..frames {
            let v = ((i as f32 * 0.05).sin() * 0.5 * 32_767.0) as i16;
            w.write_sample(v).unwrap();
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn region_fades_and_gain_apply_without_touching_the_file() {
        let sr = 48_000;
        let dir = std::env::temp_dir().join(format!("cratedeck_editor_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        write_wav(&path, sr as usize * 2, sr);
        let before = std::fs::read(&path).unwrap();
        let def = SlotDef {
            path: Some(path.clone()),
            start_sec: Some(0.5),
            end_sec: Some(1.5),
            fade_in_ms: 10.0,
            fade_out_ms: 20.0,
            gain_db: -6.0,
            ..Default::default()
        };
        let (buf, _) = load_sample(&def, sr).unwrap();
        // Region: exactly 1 s.
        assert_eq!(buf.frames(), sr as usize);
        // Fade-in: starts at silence, the first 10 ms stay below full level.
        assert_eq!(buf.samples[0], 0.0);
        let first = peak(&buf.samples[..2 * 240]);
        let mid = peak(&buf.samples[2 * 10_000..2 * 20_000]);
        assert!(first < mid * 0.6, "fade-in {first} vs {mid}");
        // Gain −6 dB: 0.5 → ≈ 0.25.
        assert!((mid - 0.25).abs() < 0.02, "gain {mid}");
        // Fade-out ends in silence.
        assert!(buf.samples[buf.samples.len() - 1].abs() < 1e-3);
        // The original file is untouched.
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Slot editor window state.
#[derive(Debug, Clone)]
pub struct EditorState {
    /// Slot being edited.
    pub slot: usize,
    /// Peaks (0..1) of the whole file, one per column.
    pub wave: Option<Arc<Vec<f32>>>,
    /// Length of the whole file in seconds.
    pub duration: f64,
    /// Decoded file and its rate (for "Normalise").
    pub samples: Option<(Arc<Vec<f32>>, u32)>,
}

/// Background job: peaks of a file for the slot editor.
pub fn spawn_editor_wave(
    slot: usize,
    path: PathBuf,
    tx: crossbeam_channel::Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-sample-wave".into())
        .spawn(move || {
            if let Ok((samples, sr)) = core_audio::track::decode_native(&path, None) {
                let frames = samples.len() / 2;
                let cols = 800usize;
                let per = (frames / cols).max(1);
                let peaks: Vec<f32> = (0..cols)
                    .map(|c| {
                        let a = (c * per).min(frames);
                        let b = ((c + 1) * per).min(frames);
                        samples[a * 2..b * 2]
                            .iter()
                            .fold(0.0f32, |m, v| m.max(v.abs()))
                    })
                    .collect();
                let _ = tx.send(WorkerMsg::EditorWave {
                    slot,
                    peaks: Arc::new(peaks),
                    samples: Arc::new(samples),
                    sample_rate: sr,
                });
                ctx.request_repaint();
            }
        });
}

/// Background job: decode a file for the headphone preview.
pub fn spawn_preview(
    path: PathBuf,
    sample_rate: u32,
    tx: crossbeam_channel::Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-sample-preview".into())
        .spawn(move || {
            if let Ok(t) = core_audio::track::load_track(0, &path, sample_rate, None) {
                let max = (MAX_SAMPLE_SECONDS * sample_rate as f64) as usize * 2;
                let mut samples = t.samples;
                samples.truncate(max);
                let _ = tx.send(WorkerMsg::PreviewReady(
                    Arc::new(SampleBuffer { id: 0, samples }),
                    path,
                ));
                ctx.request_repaint();
            }
        });
}

impl CrateDeckApp {
    /// Open the slot editor.
    pub fn sampler_edit(&mut self, slot: usize) {
        self.sampler.editor = Some(EditorState {
            slot,
            wave: None,
            duration: 0.0,
            samples: None,
        });
        if let Some(p) = self.sampler.bank.slots[slot].path.clone() {
            spawn_editor_wave(slot, p, self.tx.clone(), self.egui_ctx.clone());
        }
    }

    /// Preview a file on the headphones (toggle).
    pub fn sample_preview(&mut self, path: &Path) {
        if self.samples.preview.as_deref() == Some(path)
            && self.engine.shared.sampler_status.preview_playing.get()
        {
            self.engine.send(Command::SamplerPreview(None));
            self.samples.preview = None;
            return;
        }
        self.samples.preview = Some(path.to_path_buf());
        spawn_preview(
            path.to_path_buf(),
            self.engine.sample_rate(),
            self.tx.clone(),
            self.egui_ctx.clone(),
        );
    }
}
