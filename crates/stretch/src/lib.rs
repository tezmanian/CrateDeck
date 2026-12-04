//! Minimal safe binding to [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch)
//! (MIT, © Geraint Luff / Signalsmith Audio; C wrapper MIT © Colin Marc).
//!
//! Only what CrateDeck's keylock needs: create (allocates), set the pitch
//! transpose factor and process interleaved blocks of equal input/output
//! length (= pitch shift without time stretch). `process` and
//! `set_transpose` do not allocate and can run on the audio thread.

use std::os::raw::{c_float, c_int};

#[repr(C)]
struct Raw {
    _private: [u8; 0],
}

extern "C" {
    fn signalsmith_stretch_create_preset_default(
        channel_count: c_int,
        sample_rate: c_float,
    ) -> *mut Raw;
    fn signalsmith_stretch_create_preset_cheaper(
        channel_count: c_int,
        sample_rate: c_float,
    ) -> *mut Raw;
    fn signalsmith_stretch_destroy(handle: *mut Raw);
    fn signalsmith_stretch_reset(handle: *mut Raw);
    fn signalsmith_stretch_input_latency(handle: *mut Raw) -> usize;
    fn signalsmith_stretch_output_latency(handle: *mut Raw) -> usize;
    fn signalsmith_stretch_set_transpose_factor(
        handle: *mut Raw,
        multiplier: c_float,
        tonality_limit: c_float,
    );
    fn signalsmith_stretch_seek(
        handle: *mut Raw,
        input: *mut c_float,
        input_length: usize,
        playback_rate: f64,
    );
    fn signalsmith_stretch_process(
        handle: *mut Raw,
        input: *mut c_float,
        input_length: usize,
        output: *mut c_float,
        output_length: usize,
    );
}

/// A stereo/multi-channel pitch shifter / time stretcher.
pub struct Stretch {
    raw: *mut Raw,
    channels: usize,
}

// SAFETY: the instance is only ever used from one thread at a time (`&mut`).
unsafe impl Send for Stretch {}

impl Stretch {
    /// Default quality preset (≈ 120 ms blocks).
    pub fn new(channels: usize, sample_rate: u32) -> Self {
        // SAFETY: plain constructor; returns an owned heap object.
        let raw = unsafe {
            signalsmith_stretch_create_preset_default(channels as c_int, sample_rate as f32)
        };
        assert!(
            !raw.is_null(),
            "Signalsmith Stretch konnte nicht erzeugt werden"
        );
        Self { raw, channels }
    }

    /// Cheaper preset (smaller blocks, lower latency and CPU).
    pub fn cheaper(channels: usize, sample_rate: u32) -> Self {
        // SAFETY: see `new`.
        let raw = unsafe {
            signalsmith_stretch_create_preset_cheaper(channels as c_int, sample_rate as f32)
        };
        assert!(
            !raw.is_null(),
            "Signalsmith Stretch konnte nicht erzeugt werden"
        );
        Self { raw, channels }
    }

    /// Clear the internal state.
    pub fn reset(&mut self) {
        // SAFETY: `raw` is valid for the lifetime of `self`.
        unsafe { signalsmith_stretch_reset(self.raw) }
    }

    /// Total latency in frames (input + output).
    pub fn latency(&self) -> usize {
        // SAFETY: `raw` is valid.
        unsafe {
            signalsmith_stretch_input_latency(self.raw)
                + signalsmith_stretch_output_latency(self.raw)
        }
    }

    /// Pitch factor (1.0 = unchanged, 2.0 = one octave up).
    pub fn set_transpose(&mut self, factor: f32) {
        // SAFETY: `raw` is valid; 0 = no tonality limit.
        unsafe { signalsmith_stretch_set_transpose_factor(self.raw, factor, 0.0) }
    }

    /// Pre-roll: feed the audio that precedes the next `process` input so
    /// output starts immediately (no latency gap). Does not allocate.
    pub fn seek(&mut self, input: &mut [f32], playback_rate: f64) {
        let frames = input.len() / self.channels;
        // SAFETY: `input` holds `frames * channels` samples.
        unsafe { signalsmith_stretch_seek(self.raw, input.as_mut_ptr(), frames, playback_rate) }
    }

    /// Process interleaved frames. Input and output have the same length, so
    /// only the pitch changes.
    pub fn process(&mut self, input: &mut [f32], output: &mut [f32]) {
        assert_eq!(input.len(), output.len());
        let frames = input.len() / self.channels;
        // SAFETY: both buffers hold `frames * channels` samples; the wrapper
        // only reads `input` and writes `output`.
        unsafe {
            signalsmith_stretch_process(
                self.raw,
                input.as_mut_ptr(),
                frames,
                output.as_mut_ptr(),
                frames,
            )
        }
    }
}

impl Drop for Stretch {
    fn drop(&mut self) {
        // SAFETY: `raw` was created by the matching constructor.
        unsafe { signalsmith_stretch_destroy(self.raw) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zero_cross_freq(sig: &[f32], sr: f32) -> f32 {
        let n = sig.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        n as f32 / (sig.len() as f32 / sr)
    }

    #[test]
    fn transposes_pitch_without_changing_length() {
        let sr = 48_000.0;
        let mut st = Stretch::new(2, 48_000);
        st.set_transpose(1.0 / 1.1); // undo a 10 % speed-up
        let mut out_l = Vec::new();
        let block = 512;
        let mut t = 0usize;
        for _ in 0..(48_000 / block) * 2 {
            let mut inp: Vec<f32> = (0..block)
                .flat_map(|i| {
                    let s = (std::f32::consts::TAU * 484.0 * (t + i) as f32 / sr).sin() * 0.5;
                    [s, s]
                })
                .collect();
            t += block;
            let mut out = vec![0.0f32; block * 2];
            st.process(&mut inp, &mut out);
            out_l.extend(out.chunks(2).map(|f| f[0]));
        }
        let skip = st.latency() + 4800;
        let f = zero_cross_freq(&out_l[skip..], sr);
        assert!((f - 440.0).abs() < 6.0, "got {f} Hz");
        assert!(st.latency() > 0);
    }
}
