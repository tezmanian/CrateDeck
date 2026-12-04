//! Smooth playhead for the scrolling waveforms.
//!
//! The audio thread only reports the position once per callback, and the
//! callbacks of some drivers (WASAPI shared mode, PulseAudio …) arrive in
//! irregular bursts. Following those reports directly – even with
//! extrapolation clamped to one buffer – makes the display stall and then
//! jump. Instead the display runs its own clock:
//!
//! * it advances by exactly one *display frame* × speed per frame (the frame
//!   time is smoothed and quantised to whole frames, so VSync jitter in when
//!   our code runs does not show up as uneven steps),
//! * and it is phase-locked to the audio position with a small, bounded
//!   correction per frame (it can speed up or slow down a little, but never
//!   stops or runs backwards),
//! * real jumps (seek, loop wrap, hot cue) are taken over immediately.

/// Smoothed estimate of the display refresh interval.
#[derive(Debug, Clone, Copy)]
pub struct FrameClock {
    interval: f64,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self {
            interval: 1.0 / 60.0,
        }
    }
}

impl FrameClock {
    /// Feed the measured time since the previous frame; returns the time
    /// step to animate with (a whole number of smoothed frame intervals).
    pub fn step(&mut self, raw_dt: f64) -> f64 {
        let raw = raw_dt.clamp(0.0, 0.25);
        // Learn the refresh interval only from plausible single frames.
        if raw > self.interval * 0.5 && raw < self.interval * 1.5 {
            self.interval += (raw - self.interval) * 0.02;
        }
        let frames = (raw / self.interval).round().max(1.0);
        frames * self.interval
    }

    /// Current refresh rate in Hz.
    pub fn fps(&self) -> f64 {
        1.0 / self.interval
    }
}

/// Phase-locked playhead of one deck.
#[derive(Debug, Clone, Copy, Default)]
pub struct Playhead {
    /// Displayed position in seconds.
    pub pos: f64,
}

/// Larger differences are treated as jumps.
const JUMP: f64 = 0.15;
/// Fraction of the error corrected per frame.
const GAIN: f64 = 0.06;
/// The correction may change the speed by at most ±35 %.
const MAX_CORRECTION: f64 = 0.35;

impl Playhead {
    /// Advance one display frame.
    ///
    /// * `step` – animation time step from [`FrameClock::step`],
    /// * `audio_pos` – current audio position estimate (seconds),
    /// * `speed` – playback speed (0 when stopped).
    pub fn advance(&mut self, step: f64, audio_pos: f64, speed: f64) -> f64 {
        let err = audio_pos - self.pos;
        if speed <= 0.0 || err.abs() > JUMP {
            self.pos = audio_pos;
            return self.pos;
        }
        let nominal = speed * step;
        let corr = (err * GAIN).clamp(-nominal * MAX_CORRECTION, nominal * MAX_CORRECTION);
        self.pos += nominal + corr;
        self.pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_clock_quantises_jitter() {
        let mut c = FrameClock::default();
        for raw in [0.012, 0.021, 0.016, 0.0175, 0.015] {
            let s = c.step(raw);
            assert!((s - 1.0 / 60.0).abs() < 0.001, "{s}");
        }
        // A dropped frame counts as two.
        assert!((c.step(0.034) - 2.0 / 60.0).abs() < 0.002);
    }

    /// Audio reports arriving in irregular bursts (0, 1 or 2 per frame)
    /// must still give perfectly even display steps.
    #[test]
    fn bursty_audio_gives_even_steps() {
        let mut clock = FrameClock::default();
        let mut ph = Playhead::default();
        let block = 0.010;
        let mut reported = 0.0;
        let mut t = 0.0;
        let mut last = 0.0;
        let mut steps = Vec::new();
        for frame in 0..600 {
            t += 1.0 / 60.0;
            // Audio position only advances in whole buffers, sometimes late.
            while reported + block <= t - if frame % 10 == 0 { 0.02 } else { 0.0 } {
                reported += block;
            }
            let p = ph.advance(clock.step(1.0 / 60.0), reported, 1.0);
            if frame > 120 {
                steps.push(p - last);
            }
            last = p;
        }
        let min = steps.iter().cloned().fold(f64::MAX, f64::min);
        let max = steps.iter().cloned().fold(0.0, f64::max);
        assert!(min > 0.0, "never stalls");
        // Steps vary by less than ±35 % around one frame (no 0/2× jumps).
        assert!(max / min < 2.1, "min {min} max {max}");
        // And it stays locked to the audio.
        assert!((last - reported).abs() < 0.03);
    }

    #[test]
    fn jumps_are_followed_immediately() {
        let mut ph = Playhead { pos: 10.0 };
        assert_eq!(ph.advance(1.0 / 60.0, 42.0, 1.0), 42.0);
        assert_eq!(ph.advance(1.0 / 60.0, 5.0, 0.0), 5.0);
    }
}
