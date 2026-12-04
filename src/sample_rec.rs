//! Recording samples into the sampler ("loop recorder"): start/stop, collect
//! the frames from the engine's ring buffer, write a FLAC file into the
//! sample folder and put it on a slot.

use std::path::PathBuf;

use core_audio::capture::{source, state};
use core_audio::Command;

use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::sampler::Mode;
use crate::workers::WorkerMsg;

/// Recording lengths offered (beats; 0 = free).
pub const REC_BEATS: [f32; 6] = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0];

/// GUI state of the sample recorder.
#[derive(Debug, Default)]
pub struct CaptureUi {
    /// Source for the next recording ([`source`]).
    pub source: u32,
    /// Length in beats (0 = until stopped).
    pub beats: f32,
    /// Target slot (`None` = next free slot).
    pub slot: Option<usize>,
    /// A recording is armed or running.
    pub active: bool,
    /// Collected frames (interleaved stereo).
    pub buf: Vec<f32>,
    /// Their sample rate.
    pub sample_rate: u32,
    /// Status counter when the recording started.
    pub seq: u64,
    /// Tempo of the master when it started (for the file name).
    pub bpm: Option<f64>,
    /// Also save "loop from deck" as a file.
    pub deck_loop_as_file: bool,
}

/// File name such as `Rec 2026-12-04 15-42 126bpm 8beats.flac`, readable by
/// [`crate::sampler::beats_from_name`].
pub fn file_name(stamp: &str, bpm: Option<f64>, beats: Option<f32>) -> String {
    let mut s = format!("Rec {}", &stamp[..stamp.len().min(16)]);
    if let Some(b) = bpm.filter(|b| *b > 0.0) {
        s.push_str(&format!(" {}bpm", b.round() as i64));
    }
    if let Some(b) = beats.filter(|b| *b > 0.0) {
        s.push_str(&format!(" {}beats", b as i64));
    }
    s.push_str(".flac");
    s
}

/// Write interleaved stereo as 16-bit FLAC on a background thread and report
/// the result for `slot`.
pub fn spawn_write(
    samples: Vec<f32>,
    sample_rate: u32,
    path: PathBuf,
    slot: usize,
    beats: Option<f32>,
    tx: crossbeam_channel::Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-sample-write".into())
        .spawn(move || {
            let pcm: Vec<i16> = samples
                .iter()
                .map(|v| (v.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
                .collect();
            let res = path
                .parent()
                .map(std::fs::create_dir_all)
                .unwrap_or(Ok(()))
                .map_err(|e| e.to_string())
                .and_then(|_| crate::stems_cache::write_flac(&path, &pcm, sample_rate));
            let _ = tx.send(WorkerMsg::SampleRecorded {
                slot,
                beats,
                result: res.map(|_| path),
            });
            ctx.request_repaint();
        });
}

impl CrateDeckApp {
    /// Master deck for tempo: SYNC master, else the first playing deck.
    fn rec_master(&self) -> Option<usize> {
        let st = &self.engine.shared.deck_status;
        (0..core_audio::NUM_DECKS)
            .find(|&d| st[d].leader.get() && st[d].playing.get() && st[d].bpm.get() > 0.0)
            .or_else(|| {
                (0..core_audio::NUM_DECKS).find(|&d| st[d].playing.get() && st[d].bpm.get() > 0.0)
            })
    }

    /// Is the audio input free (not used for timecode)?
    pub fn rec_input_available(&self) -> bool {
        !self.cfg.timecode.enabled
    }

    /// Start a sample recording with the settings in `self.capture`.
    pub fn sample_rec_start(&mut self) -> Result<(), String> {
        if self.capture.active {
            return Ok(());
        }
        let beats = self.capture.beats;
        let master = self.rec_master();
        if beats > 0.0 && master.is_none() {
            return Err(tr("Für eine Aufnahme in Beats muss ein Deck mit Tempo laufen").into());
        }
        if self.capture.slot.is_none() && self.free_slot().is_none() {
            return Err(tr("Kein freier Sampler-Slot – Slot wählen oder einen leeren").into());
        }
        let st = &self.engine.shared;
        self.capture.bpm = master.map(|m| st.deck_status[m].bpm.get());
        self.capture.seq = st.sampler_status.rec_seq.get();
        self.capture.buf.clear();
        if self.capture.source == source::INPUT {
            if !self.rec_input_available() {
                return Err(tr("Der Audio-Eingang wird gerade für Timecode benutzt").into());
            }
            // Input: exact length at the input rate; quantized start from the
            // master's beat phase (approximate: input latency is unknown).
            let (len, delay) = match master {
                Some(m) => {
                    let bpm = st.deck_status[m].bpm.get().max(1.0);
                    let beat = 60.0 / bpm;
                    let phase = st.deck_status[m].beat_phase.get() as f64;
                    let delay = if st.mixer.quantize.get() {
                        (1.0 - phase).rem_euclid(1.0) * beat
                    } else {
                        0.0
                    };
                    ((beats > 0.0).then_some(beats as f64 * beat), delay)
                }
                None => (None, 0.0),
            };
            let tc = self.cfg.timecode.clone();
            let sr = self
                .engine
                .start_input_capture(&tc, len, delay)
                .map_err(|e| tf!("Audio-Eingang: {e}", "Audio input: {e}"))?;
            self.capture.sample_rate = sr;
        } else {
            self.capture.sample_rate = self.engine.sample_rate();
            self.engine.send(Command::SampleCaptureStart {
                source: self.capture.source,
                beats,
            });
        }
        self.capture.active = true;
        Ok(())
    }

    /// Stop the running recording (free length ends here).
    pub fn sample_rec_stop(&mut self) {
        if !self.capture.active {
            return;
        }
        if self.engine.input_capture_active() {
            let sr = self.engine.drain_capture(&mut self.capture.buf);
            self.capture.sample_rate = sr;
            self.engine.stop_input_capture();
        } else {
            self.engine.send(Command::SampleCaptureStop);
        }
    }

    /// Start or stop (record button, MIDI, keyboard).
    pub fn sample_rec_toggle(&mut self) {
        if self.capture.active {
            self.sample_rec_stop();
        } else if let Err(e) = self.sample_rec_start() {
            self.set_status(e, true);
        }
    }

    fn free_slot(&self) -> Option<usize> {
        self.sampler
            .bank
            .slots
            .iter()
            .position(|s| s.path.is_none())
    }

    /// Collect recorded frames; finish when the engine reports the end.
    /// Called every frame.
    pub fn sample_rec_poll(&mut self) {
        if !self.capture.active {
            return;
        }
        let sr = self.engine.drain_capture(&mut self.capture.buf);
        self.capture.sample_rate = sr;
        let sh = self.engine.shared.clone();
        let st = &sh.sampler_status;
        self.egui_ctx.request_repaint();
        if st.rec_seq.get() == self.capture.seq {
            return;
        }
        // Finished: take the rest and write the file.
        let _ = self.engine.drain_capture(&mut self.capture.buf);
        if self.engine.input_capture_active() {
            self.engine.stop_input_capture();
        }
        self.capture.active = false;
        let samples = std::mem::take(&mut self.capture.buf);
        if samples.len() < 2 * 64 {
            self.set_status(tr("Aufnahme zu kurz – nichts gespeichert"), true);
            return;
        }
        if st.rec_overflow.get() {
            self.set_status(tr("Aufnahme nach 60 s beendet"), false);
        }
        let Some(slot) = self.capture.slot.or_else(|| self.free_slot()) else {
            self.set_status(tr("Kein freier Sampler-Slot"), true);
            return;
        };
        let beats = (self.capture.beats > 0.0).then_some(self.capture.beats);
        let name = file_name(&crate::app::chrono_like_stamp(), self.capture.bpm, beats);
        let path = crate::samples::default_dir().join(name);
        spawn_write(
            samples,
            self.capture.sample_rate,
            path,
            slot,
            beats,
            self.tx.clone(),
            self.egui_ctx.clone(),
        );
    }

    /// A recorded (or deck-loop) file was written: put it on the slot.
    pub fn sample_recorded(
        &mut self,
        slot: usize,
        beats: Option<f32>,
        result: Result<PathBuf, String>,
    ) {
        match result {
            Ok(path) => {
                let ctx = self.egui_ctx.clone();
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let def = &mut self.sampler.bank.slots[slot];
                def.path = Some(path.clone());
                def.start_sec = None;
                def.end_sec = None;
                def.name = name;
                if let Some(b) = beats {
                    def.mode = Mode::Loop;
                    def.sync = true;
                    def.beats = b;
                }
                self.sampler_reload(slot, &ctx);
                self.sampler_save();
                self.samples_rescan();
                self.set_status(
                    tf!(
                        "Sample aufgenommen: Slot {} ({})",
                        "Sample recorded: slot {} ({})",
                        slot + 1,
                        path.display()
                    ),
                    false,
                );
            }
            Err(e) => self.set_status(
                tf!(
                    "Aufnahme nicht gespeichert: {e}",
                    "Recording not saved: {e}"
                ),
                true,
            ),
        }
    }

    /// "Take the loop from deck" and save it as an own file (the bank then
    /// doesn't depend on the library track).
    pub fn sampler_deck_loop_to_file(&mut self, slot: usize, d: usize) -> Result<(), String> {
        let st = &self.engine.shared.deck_status[d];
        if !st.loop_active.get() {
            return Err(tr("Auf diesem Deck läuft kein Loop").into());
        }
        let (a, b) = (st.loop_in.get(), st.loop_out.get());
        let l = self.decks[d]
            .loaded
            .as_ref()
            .ok_or_else(|| tr("Kein Track geladen").to_string())?;
        let sr = l.buffer.sample_rate;
        let frames = l.buffer.samples.len() / 2;
        let i0 = ((a * sr as f64) as usize).min(frames);
        let i1 = ((b * sr as f64) as usize).clamp(i0, frames);
        let samples = l.buffer.samples[i0 * 2..i1 * 2].to_vec();
        let beats = if l.bpm > 0.0 {
            crate::sampler::beats_from_tempo(b - a, l.bpm)
        } else {
            None
        };
        let bpm = (l.bpm > 0.0).then_some(l.bpm);
        let stamp = crate::app::chrono_like_stamp();
        let mut name = file_name(&stamp, bpm, beats);
        name = name.replacen("Rec", &format!("Loop {}", sanitize(&l.title)), 1);
        let path = crate::samples::default_dir().join(name);
        spawn_write(
            samples,
            sr,
            path,
            slot,
            beats.or(Some(4.0)),
            self.tx.clone(),
            self.egui_ctx.clone(),
        );
        Ok(())
    }
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Recording state for the UI: (state, progress 0..1 or seconds for free).
pub fn rec_display(app: &CrateDeckApp) -> (u32, f32) {
    let st = &app.engine.shared.sampler_status;
    let s = st.rec_state.get();
    let frames = st.rec_frames.get() as f32;
    let target = st.rec_target.get() as f32;
    let p = if target > 0.0 {
        frames / target
    } else {
        frames / app.capture.sample_rate.max(1) as f32
    };
    (
        if app.capture.active {
            s.max(state::WAITING)
        } else {
            state::IDLE
        },
        p,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_read_back() {
        let n = file_name("2026-12-04 15-42-07", Some(125.6), Some(8.0));
        assert_eq!(n, "Rec 2026-12-04 15-42 126bpm 8beats.flac");
        let stem = n.trim_end_matches(".flac");
        assert_eq!(crate::sampler::beats_from_name(stem), Some(8.0));
        assert_eq!(crate::samples::bpm_from_name(stem), Some(126.0));
        assert_eq!(
            file_name("2026-12-04 15-42-07", None, None),
            "Rec 2026-12-04 15-42.flac"
        );
    }
}
