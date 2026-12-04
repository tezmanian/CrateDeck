//! Integrated loudness (EBU R128 / ITU-R BS.1770, in LUFS) for Auto-Gain.
//!
//! Every track gets one loudness value from the background analysis. On
//! load the deck's trim is set to `target − loudness`, so tracks from
//! different sources play at the same perceived level.

/// Integrated loudness of interleaved stereo audio in LUFS, or `None` for
/// silence / too short input.
pub fn integrated_lufs(interleaved: &[f32], sample_rate: u32) -> Option<f64> {
    let mut meter = ebur128::EbuR128::new(2, sample_rate.max(1), ebur128::Mode::I).ok()?;
    // Feed in chunks (the meter keeps its own state).
    for chunk in interleaved.chunks(2 * 65_536) {
        meter.add_frames_f32(chunk).ok()?;
    }
    let l = meter.loudness_global().ok()?;
    l.is_finite().then_some(l)
}

/// Auto-Gain in dB for a track of `lufs` loudness, clamped to the trim
/// range (±12 dB).
pub fn auto_gain_db(lufs: f64, target_lufs: f64) -> f64 {
    (target_lufs - lufs).clamp(-12.0, 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f32, secs: f32, sr: u32) -> Vec<f32> {
        let n = (secs * sr as f32) as usize;
        (0..n)
            .flat_map(|i| {
                let s = amp * (std::f32::consts::TAU * 1000.0 * i as f32 / sr as f32).sin();
                [s, s]
            })
            .collect()
    }

    #[test]
    fn louder_signal_measures_louder() {
        let quiet = integrated_lufs(&sine(0.05, 5.0, 48_000), 48_000).unwrap();
        let loud = integrated_lufs(&sine(0.5, 5.0, 48_000), 48_000).unwrap();
        // 20 dB more level → 20 LU more loudness.
        assert!((loud - quiet - 20.0).abs() < 0.2, "{quiet} {loud}");
        // A stereo 1 kHz sine at −6 dBFS peak is roughly −6 LUFS.
        assert!((loud + 6.0).abs() < 1.5, "{loud}");
    }

    #[test]
    fn silence_has_no_loudness() {
        assert!(integrated_lufs(&vec![0.0; 96_000], 48_000).is_none());
    }

    #[test]
    fn gain_is_clamped() {
        assert_eq!(auto_gain_db(-14.0, -11.0), 3.0);
        assert_eq!(auto_gain_db(-40.0, -11.0), 12.0);
        assert_eq!(auto_gain_db(0.0, -11.0), -11.0);
    }
}
