//! Library preview: its own voice that only goes to the headphones (cue
//! bus), never to the master – no sync, no effects. Plays a decoded
//! segment of a track (any sample rate, linear interpolation) with short
//! fades so starting, jumping and stopping never click. No allocation in
//! [`PreviewVoice::render`].

use std::sync::Arc;

use crate::atomic::{AtomicF64, AtomicU64Cell, Flag};

/// A decoded part of a track for the preview.
#[derive(Debug, Clone, Default)]
pub struct PreviewBuffer {
    /// Library id of the track.
    pub track: u64,
    /// Interleaved stereo samples.
    pub samples: Vec<f32>,
    /// Sample rate of `samples`.
    pub rate: u32,
    /// Where `samples` start in the track (seconds).
    pub offset_secs: f64,
}

impl PreviewBuffer {
    /// Number of frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
}

/// Preview status for the GUI.
#[derive(Debug, Default)]
pub struct PreviewStatus {
    /// Something plays.
    pub playing: Flag,
    /// Track playing (0 = none).
    pub track: AtomicU64Cell,
    /// Play position in the track (seconds).
    pub pos_secs: AtomicF64,
}

/// Fade length in seconds.
const FADE_SECS: f32 = 0.008;

/// The preview voice (audio thread).
#[derive(Debug, Default)]
pub struct PreviewVoice {
    buf: Option<Arc<PreviewBuffer>>,
    /// Next buffer, started after the current one faded out.
    next: Option<Arc<PreviewBuffer>>,
    pos: f64,
    gain: f32,
    stopping: bool,
}

impl PreviewVoice {
    /// Play `buf` (fades the current one out first). Returns a buffer that
    /// is no longer needed (to be freed off the audio thread).
    pub fn play(&mut self, buf: Arc<PreviewBuffer>) -> Option<Arc<PreviewBuffer>> {
        if self.buf.is_none() {
            self.buf = Some(buf);
            self.pos = 0.0;
            self.gain = 0.0;
            self.stopping = false;
            return None;
        }
        self.stopping = true;
        self.next.replace(buf)
    }

    /// Stop with a short fade.
    pub fn stop(&mut self) -> Option<Arc<PreviewBuffer>> {
        self.stopping = true;
        self.next.take()
    }

    /// Add the preview to `out` (the cue bus) at `rate` Hz with volume
    /// `vol`. Returns a finished buffer to free.
    pub fn render(
        &mut self,
        out: &mut [[f32; 2]],
        rate: u32,
        vol: f32,
        st: &PreviewStatus,
    ) -> Option<Arc<PreviewBuffer>> {
        let mut done = None;
        let step_gain = 1.0 / (FADE_SECS * rate.max(1) as f32);
        for o in out.iter_mut() {
            let Some(b) = self.buf.as_ref() else {
                break;
            };
            let n = b.frames();
            let i = self.pos as usize;
            if i + 1 >= n {
                self.stopping = true;
                self.gain = 0.0;
            } else {
                let fr = (self.pos - i as f64) as f32;
                let s = &b.samples;
                let l = s[2 * i] + (s[2 * i + 2] - s[2 * i]) * fr;
                let r = s[2 * i + 1] + (s[2 * i + 3] - s[2 * i + 1]) * fr;
                o[0] += l * self.gain * vol;
                o[1] += r * self.gain * vol;
                self.pos += b.rate as f64 / rate.max(1) as f64;
            }
            if self.stopping {
                self.gain -= step_gain;
                if self.gain <= 0.0 {
                    self.gain = 0.0;
                    done = self.buf.take();
                    if let Some(nb) = self.next.take() {
                        self.buf = Some(nb);
                        self.pos = 0.0;
                        self.stopping = false;
                    }
                }
            } else if self.gain < 1.0 {
                self.gain = (self.gain + step_gain).min(1.0);
            }
        }
        match &self.buf {
            Some(b) => {
                st.playing.set(true);
                st.track.set(b.track);
                st.pos_secs
                    .set(b.offset_secs + self.pos / b.rate.max(1) as f64);
            }
            None => {
                st.playing.set(false);
                st.track.set(0);
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(track: u64, rate: u32, secs: f64, offset: f64) -> Arc<PreviewBuffer> {
        let n = (rate as f64 * secs) as usize;
        Arc::new(PreviewBuffer {
            track,
            samples: vec![0.5; n * 2],
            rate,
            offset_secs: offset,
        })
    }

    #[test]
    fn plays_on_the_cue_bus_fades_and_reports_the_position() {
        let st = PreviewStatus::default();
        let mut v = PreviewVoice::default();
        assert!(v.play(buf(7, 44_100, 1.0, 30.0)).is_none());
        let mut out = vec![[0.0f32; 2]; 4800];
        v.render(&mut out, 48_000, 1.0, &st);
        assert!(out[0][0].abs() < 0.01, "fade in, no click");
        assert!((out[4000][0] - 0.5).abs() < 1e-3);
        assert!(st.playing.get());
        assert_eq!(st.track.get(), 7);
        assert!(
            (st.pos_secs.get() - 30.1).abs() < 0.002,
            "{}",
            st.pos_secs.get()
        );
        // Another track: the old one fades out, then the new one starts.
        assert!(v.play(buf(8, 48_000, 1.0, 10.0)).is_none());
        let mut out = vec![[0.0f32; 2]; 4800];
        let old = v.render(&mut out, 48_000, 1.0, &st);
        assert_eq!(old.map(|b| b.track), Some(7));
        assert_eq!(st.track.get(), 8);
        // Stop: silent afterwards.
        v.stop();
        let mut out = vec![[0.0f32; 2]; 4800];
        let gone = v.render(&mut out, 48_000, 1.0, &st);
        assert_eq!(gone.map(|b| b.track), Some(8));
        assert!(!st.playing.get());
        assert!(out[4000][0] == 0.0);
        // The end of the segment stops by itself.
        v.play(buf(9, 48_000, 0.01, 0.0));
        let mut out = vec![[0.0f32; 2]; 4800];
        v.render(&mut out, 48_000, 1.0, &st);
        assert!(!st.playing.get());
    }
}
