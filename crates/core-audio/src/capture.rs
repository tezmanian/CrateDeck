//! Sample recording ("loop recorder") from the master or a deck.
//!
//! The audio thread only copies frames into a pre-allocated lock-free ring
//! buffer (`rtrb`, created with the engine, 60 s); encoding and writing the
//! file happen on the GUI side. With a beat length the recording starts on
//! the next beat of the master (QUANT) and stops after exactly
//! `beats × frames_per_beat` frames.

use rtrb::Producer;

use crate::params::SamplerStatus;
use crate::sampler::MasterClock;

/// Longest recording (seconds) – size of the ring buffer.
pub const CAPTURE_SECONDS: usize = 60;

/// Capture states published in [`SamplerStatus::rec_state`].
pub mod state {
    /// Nothing happens.
    pub const IDLE: u32 = 0;
    /// Waiting for the next beat.
    pub const WAITING: u32 = 1;
    /// Recording.
    pub const RECORDING: u32 = 2;
}

/// Where a recording takes its sound from.
pub mod source {
    /// Master output (after the master volume).
    pub const MASTER: u32 = 0;
    /// Deck `n` is `DECK0 + n` (after EQ and FX, before fader/crossfader).
    pub const DECK0: u32 = 1;
    /// Audio input (handled by a separate input stream, not the engine).
    pub const INPUT: u32 = 100;
}

/// Capture state owned by the audio thread.
pub struct Capture {
    tx: Option<Producer<f32>>,
    state: u32,
    source: u32,
    beats: f32,
    quantize: bool,
    countdown: Option<usize>,
    left: Option<u64>,
    recorded: u64,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            tx: None,
            state: state::IDLE,
            source: source::MASTER,
            beats: 0.0,
            quantize: false,
            countdown: None,
            left: None,
            recorded: 0,
        }
    }
}

impl Capture {
    /// Attach the ring buffer (created outside the audio thread).
    pub fn set_output(&mut self, tx: Producer<f32>) {
        self.tx = Some(tx);
    }

    /// Selected source.
    pub fn source(&self) -> u32 {
        self.source
    }

    /// Arm a recording. `beats == 0` records until [`Capture::stop`].
    pub fn start(&mut self, source: u32, beats: f32, quantize: bool) {
        self.source = source;
        self.beats = beats.max(0.0);
        self.quantize = quantize;
        self.countdown = None;
        self.left = None;
        self.recorded = 0;
        self.state = state::WAITING;
    }

    /// Stop now (free recordings end here; armed ones are cancelled).
    pub fn stop(&mut self, st: &SamplerStatus) {
        if self.state != state::IDLE {
            self.finish(st);
        }
    }

    fn finish(&mut self, st: &SamplerStatus) {
        self.state = state::IDLE;
        st.rec_state.set(state::IDLE);
        st.rec_frames.set(self.recorded);
        st.rec_seq.set(st.rec_seq.get().wrapping_add(1));
    }

    /// Feed one block of the selected source (called after the mix).
    pub fn process(&mut self, block: &[[f32; 2]], clock: Option<MasterClock>, st: &SamplerStatus) {
        if self.state == state::IDLE {
            return;
        }
        let n = block.len();
        let mut from = 0usize;
        if self.state == state::WAITING {
            // Length and start position from the master clock (taken at the
            // start of this block).
            if self.countdown.is_none() {
                let (wait, target) = match clock {
                    Some(c) if c.frames_per_beat > 1.0 => {
                        let wait = if self.quantize {
                            ((c.beat.ceil() - c.beat) * c.frames_per_beat).round() as usize
                        } else {
                            0
                        };
                        let target = (self.beats > 0.0)
                            .then(|| (self.beats as f64 * c.frames_per_beat).round() as u64);
                        (wait, target)
                    }
                    // No master: start at once; beat lengths need a tempo.
                    _ => (0, None),
                };
                self.countdown = Some(wait);
                self.left = target;
                st.rec_target.set(target.unwrap_or(0));
            }
            let c = self.countdown.unwrap_or(0);
            if c >= n {
                self.countdown = Some(c - n);
                st.rec_state.set(state::WAITING);
                return;
            }
            from = c;
            self.state = state::RECORDING;
        }
        st.rec_state.set(state::RECORDING);
        let Some(tx) = self.tx.as_mut() else {
            self.finish(st);
            return;
        };
        for f in &block[from..] {
            if self.left == Some(0) {
                break;
            }
            if tx.slots() < 2 {
                // Buffer full (60 s): end the recording here.
                st.rec_overflow.set(true);
                self.left = Some(0);
                break;
            }
            let _ = tx.push(f[0]);
            let _ = tx.push(f[1]);
            self.recorded += 1;
            if let Some(l) = self.left.as_mut() {
                *l -= 1;
            }
        }
        st.rec_frames.set(self.recorded);
        if self.left == Some(0) {
            self.finish(st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        cap: &mut Capture,
        st: &SamplerStatus,
        mut clock: MasterClock,
        frames: usize,
        block: usize,
    ) -> usize {
        // The source is a ramp so the first recorded frame shows its index.
        let mut done = 0;
        while done < frames {
            let n = block.min(frames - done);
            let b: Vec<[f32; 2]> = (done..done + n).map(|i| [i as f32, i as f32]).collect();
            cap.process(&b, Some(clock), st);
            clock.beat += n as f64 / clock.frames_per_beat;
            done += n;
        }
        done
    }

    #[test]
    fn eight_beats_at_126_bpm_are_exact_and_start_on_the_beat() {
        let sr = 48_000.0;
        let (tx, mut rx) = rtrb::RingBuffer::<f32>::new(sr as usize * 2 * CAPTURE_SECONDS);
        let st = SamplerStatus::default();
        let mut cap = Capture::default();
        cap.set_output(tx);
        let fpb = 60.0 / 126.0 * sr;
        let clock = MasterClock {
            beat: 12.37,
            frames_per_beat: fpb,
            bpm: 126.0,
        };
        cap.start(source::MASTER, 8.0, true);
        run(&mut cap, &st, clock, 300_000, 512);
        let mut v = Vec::new();
        while let Ok(x) = rx.pop() {
            v.push(x);
        }
        let frames = v.len() / 2;
        let expected = (8.0 * 60.0 / 126.0 * sr).round() as usize;
        assert_eq!(frames, expected);
        // First recorded frame: the next beat (13.0) is 0.63 beats away.
        let start = v[0] as f64;
        let want = ((13.0 - 12.37) * fpb).round();
        assert!(
            (start - want).abs() <= 1.0,
            "started at {start}, beat at {want}"
        );
        assert_eq!(st.rec_state.get(), state::IDLE);
        assert_eq!(st.rec_seq.get(), 1);
        assert_eq!(st.rec_frames.get() as usize, expected);
    }

    #[test]
    fn free_recording_runs_until_stopped() {
        let (tx, mut rx) = rtrb::RingBuffer::<f32>::new(48_000 * 2);
        let st = SamplerStatus::default();
        let mut cap = Capture::default();
        cap.set_output(tx);
        let clock = MasterClock {
            beat: 0.5,
            frames_per_beat: 24_000.0,
            bpm: 120.0,
        };
        cap.start(source::DECK0, 0.0, false);
        run(&mut cap, &st, clock, 10_000, 500);
        assert_eq!(st.rec_state.get(), state::RECORDING);
        cap.stop(&st);
        assert_eq!(st.rec_state.get(), state::IDLE);
        let mut n = 0;
        while rx.pop().is_ok() {
            n += 1;
        }
        assert_eq!(n / 2, 10_000);
    }
}
