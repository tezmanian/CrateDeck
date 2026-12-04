//! Synthesised demo tracks, so CrateDeck can be tried without a music
//! collection (and so screenshots show something meaningful).

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};

/// Parameters of a demo track.
pub struct DemoSpec {
    /// File/title name.
    pub title: &'static str,
    /// Artist.
    pub artist: &'static str,
    /// Tempo.
    pub bpm: f64,
    /// Root note (MIDI number) of the bass line.
    pub root: i32,
    /// Minor key?
    pub minor: bool,
    /// Length in seconds.
    pub seconds: f64,
}

/// The two built-in demo tracks.
pub const DEMOS: [DemoSpec; 2] = [
    DemoSpec {
        title: "Demo Groove",
        artist: "CrateDeck",
        bpm: 124.0,
        root: 45, // A
        minor: true,
        seconds: 96.0,
    },
    DemoSpec {
        title: "Night Signal",
        artist: "CrateDeck",
        bpm: 128.0,
        root: 40, // E
        minor: true,
        seconds: 96.0,
    },
];

fn hz(midi: i32) -> f32 {
    440.0 * 2f32.powf((midi - 69) as f32 / 12.0)
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// Render a demo track as interleaved stereo.
pub fn render(spec: &DemoSpec, sr: u32) -> Vec<f32> {
    let n = (spec.seconds * sr as f64) as usize;
    let beat = 60.0 / spec.bpm;
    let bar = beat * 4.0;
    let third = if spec.minor { 3 } else { 4 };
    let progression = [0, 0, 5, 7]; // i – i – iv – v (in semitones)
    let mut out = Vec::with_capacity(n * 2);
    let mut rng = Rng(0xC0FF_EE11);
    let mut hp_state = 0.0f32;
    for i in 0..n {
        let t = i as f64 / sr as f64;
        let bar_idx = (t / bar) as usize;
        let section = bar_idx / 8; // 8-bar sections
        let breakdown = section % 4 == 2;
        let intro = section == 0;
        let tb = (t % beat) as f32;
        let mut l = 0.0f32;
        let mut r = 0.0f32;
        // Kick (not in the breakdown).
        if !breakdown {
            let env = (-tb * 16.0).exp();
            let f = 48.0 + 110.0 * (-tb * 28.0).exp();
            let k = 0.85 * env * (TAU * f * tb).sin();
            l += k;
            r += k;
        }
        // Off-beat hats (filtered noise).
        let th = ((t + beat / 2.0) % beat) as f32;
        let noise = rng.next();
        hp_state = 0.6 * hp_state + 0.4 * noise;
        let hat = (noise - hp_state) * (-th * 70.0).exp() * if intro { 0.12 } else { 0.22 };
        l += hat * 0.9;
        r += hat;
        // Bass line on the off-beats.
        let chord = progression[bar_idx % 4];
        if !intro {
            let tb2 = ((t + beat / 2.0) % beat) as f32;
            let f = hz(spec.root + chord);
            let env = (-tb2 * 6.0).exp();
            let saw = 2.0 * ((f * t as f32) % 1.0) - 1.0;
            let b = 0.30 * env * (0.6 * saw + 0.4 * (TAU * f * t as f32).sin());
            l += b;
            r += b;
        }
        // Pad chord (louder in the breakdown).
        let root = spec.root + 24 + chord;
        let pad_gain = if breakdown { 0.10 } else { 0.045 };
        for (k, iv) in [0, third, 7, 12].iter().enumerate() {
            let f = hz(root + iv);
            let detune = 1.0 + 0.002 * (k as f32 - 1.5);
            let s = (TAU * f * detune * t as f32).sin();
            if k % 2 == 0 {
                l += s * pad_gain;
            } else {
                r += s * pad_gain;
            }
        }
        // Lead stab every other beat in the main sections.
        if section % 4 == 3 || section % 4 == 1 {
            let ts = (t % (beat * 2.0)) as f32;
            let f = hz(spec.root
                + 36
                + chord
                + if (bar_idx / 2).is_multiple_of(2) {
                    7
                } else {
                    third
                });
            let s = 0.12 * (-ts * 9.0).exp() * (TAU * f * t as f32).sin().signum() * 0.5;
            l += s;
            r += s * 0.8;
        }
        // Fade in/out.
        let fade = ((t / 2.0).min(1.0) * ((spec.seconds - t) / 3.0).clamp(0.0, 1.0)) as f32;
        out.push((l * fade).clamp(-1.0, 1.0));
        out.push((r * fade).clamp(-1.0, 1.0));
    }
    out
}

/// Write the demo tracks as WAV files into `dir` and return their paths.
pub fn write_demo_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let sr = 44_100;
    let mut paths = Vec::new();
    for spec in &DEMOS {
        let path = dir.join(format!("{} - {}.wav", spec.artist, spec.title));
        if !path.exists() {
            let samples = render(spec, sr);
            let wav = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut w = hound::WavWriter::create(&path, wav).map_err(std::io::Error::other)?;
            for s in samples {
                w.write_sample((s * 32_000.0) as i16)
                    .map_err(std::io::Error::other)?;
            }
            w.finalize().map_err(std::io::Error::other)?;
        }
        paths.push(path);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_tempo_is_detected() {
        let sr = 22_050;
        let spec = &DEMOS[1];
        let st = render(spec, sr);
        let mono = analysis::downmix_stereo(&st);
        let r = analysis::detect_bpm(&mono, sr, &Default::default()).unwrap();
        assert!((r.bpm - spec.bpm).abs() < 0.05, "{}", r.bpm);
    }
}
