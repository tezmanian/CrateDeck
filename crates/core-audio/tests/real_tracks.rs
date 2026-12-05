//! Grid analysis on real tracks (manual measurement, not run in CI).
//!
//! `CRATEDECK_TRACKS="a.mp3;b.flac" cargo test --release -p core-audio
//! --test real_tracks -- --ignored --nocapture`
//!
//! For every file: tempo, constant or variable, number of markers, how far
//! the clearly audible beats are from the constant and from the chosen grid
//! (98 % quantile), and the time the whole analysis takes.

use std::time::Instant;

use analysis::beattrack::{analyse_grid, analysis_beats, grid_error};
use analysis::bpm::{detect_bpm_from_envelope, onset_envelope, BpmOptions};
use analysis::grid::BeatGrid;

#[test]
#[ignore]
fn analyse_real_tracks() {
    let Ok(list) = std::env::var("CRATEDECK_TRACKS") else {
        eprintln!("CRATEDECK_TRACKS not set");
        return;
    };
    for path in list.split(';').filter(|p| !p.trim().is_empty()) {
        let path = std::path::Path::new(path.trim());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let (samples, sr) = match core_audio::track::decode_native(path, None) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("{name}: {e}");
                continue;
            }
        };
        let mono = analysis::downmix_stereo(&samples);
        let secs = mono.len() as f64 / sr as f64;
        let t0 = Instant::now();
        let full = analysis::analyze_mono(&mono, sr, &BpmOptions::default());
        let took = t0.elapsed().as_secs_f64();
        // The same steps again, to measure the fit.
        let env = onset_envelope(&mono, sr);
        let Some(b) = detect_bpm_from_envelope(&env, &BpmOptions::default()) else {
            eprintln!("{name}: no tempo");
            continue;
        };
        let first = BeatGrid::constant(b.bpm, b.first_beat_sec);
        let (beats, _) = analysis_beats(&mono, sr, &env, &first);
        let constant = BeatGrid::constant(full.bpm, full.grid_offset_sec);
        // Time of the grid step alone (beat following and fitting).
        let t1 = Instant::now();
        let _ = analyse_grid(&mono, sr, &env, b.bpm, b.first_beat_sec);
        let grid_took = t1.elapsed().as_secs_f64();
        let chosen = if full.grid.len() > 1 {
            BeatGrid::from_markers(full.grid.clone())
        } else {
            constant.clone()
        };
        let (lo, hi) = chosen.bpm_range();
        eprintln!(
            "{name}: {:.0} s, {:.2} BPM, {} – {} marker(s), {:.1}–{:.1} BPM; beats off (98 %): constant {:.1} ms, grid {:.1} ms; analysis {:.2} s, of which the grid {:.2} s",
            secs,
            full.bpm,
            if chosen.is_variable() { "variable" } else { "constant" },
            chosen.markers.len(),
            lo,
            hi,
            grid_error(&constant, &beats) * 1000.0,
            grid_error(&chosen, &beats) * 1000.0,
            took,
            grid_took
        );
    }
}
