//! Timecode vinyl (DVS) decoding – relative mode.
//!
//! A timecode record carries a stereo sine carrier whose left and right
//! channels are 90° apart (quadrature). Interpreting `(L, R)` as a point on
//! a circle, the record's speed is the angular velocity of that point and the
//! direction of rotation is the playing direction:
//!
//! ```text
//! speed = (dφ/dt) / (2π · f_carrier)      φ = atan2(R, L)
//! ```
//!
//! This works for every common timecode (the carrier frequencies differ) and
//! gives speed, direction, scratching and "needle lifted" (signal gone).
//! The *absolute* position encoded in the vendors' bit streams is decoded by
//! [`crate::timecode_abs`]; this module gives the speed (relative mode), which
//! also carries the deck in between and whenever no position is valid.
//!
//! Everything here is allocation-free and runs inside the audio input
//! callback.

use serde::{Deserialize, Serialize};

use crate::NUM_DECKS;

/// Supported timecode families (by carrier frequency).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TimecodeType {
    /// 1 kHz carrier (Serato-style control vinyl).
    #[default]
    Carrier1000,
    /// 2 kHz carrier (Traktor-style control vinyl).
    Carrier2000,
    /// 2 kHz carrier, Traktor Scratch MK2 position code.
    Carrier2000Mk2,
    /// 1.3 kHz carrier (MixVibes-style control vinyl).
    Carrier1300,
}

impl TimecodeType {
    /// All types for selection lists.
    pub const ALL: [TimecodeType; 4] = [
        TimecodeType::Carrier1000,
        TimecodeType::Carrier2000,
        TimecodeType::Carrier2000Mk2,
        TimecodeType::Carrier1300,
    ];

    /// Carrier frequency in Hz at 33⅓ rpm and 0 %.
    pub fn carrier_hz(self) -> f32 {
        match self {
            TimecodeType::Carrier1000 => 1000.0,
            TimecodeType::Carrier2000 | TimecodeType::Carrier2000Mk2 => 2000.0,
            TimecodeType::Carrier1300 => 1300.0,
        }
    }

    /// Display name.
    pub fn label(self) -> &'static str {
        match self {
            TimecodeType::Carrier1000 => "1 kHz (Serato-kompatibel)",
            TimecodeType::Carrier2000 => "2 kHz (Traktor-kompatibel, MK1)",
            TimecodeType::Carrier2000Mk2 => "2 kHz (Traktor-kompatibel, MK2)",
            TimecodeType::Carrier1300 => "1,3 kHz (MixVibes-kompatibel)",
        }
    }
}

/// Settings of the timecode input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimecodeConfig {
    /// Read timecode at all.
    pub enabled: bool,
    /// Audio host (driver) of the input, `None` = default.
    pub host: Option<String>,
    /// Input device, `None` = default.
    pub device: Option<String>,
    /// Timecode family.
    pub kind: TimecodeType,
    /// First input channel (0-based) of the stereo pair per deck; `None` = off.
    /// Stored as a list of integers (−1 = off) of any length: files from
    /// two-deck versions have two entries, TOML has no "none" in arrays.
    #[serde(
        serialize_with = "per_deck::ser_channels",
        deserialize_with = "per_deck::de_channels"
    )]
    pub channels: [Option<u32>; NUM_DECKS],
    /// Swap the direction per deck (if L/R are wired the other way round).
    #[serde(deserialize_with = "per_deck::de_bools")]
    pub invert: [bool; NUM_DECKS],
    /// Speed of the record at 0 % (45 rpm records = 1.35).
    /// Mode per deck: 0 = absolute, 1 = relative, 2 = internal. Saved and
    /// restored at start (without a signal the deck runs internally until
    /// one comes).
    #[serde(
        serialize_with = "per_deck::ser_modes",
        deserialize_with = "per_deck::de_modes"
    )]
    pub modes: [u32; NUM_DECKS],
    /// What the input pair of a deck is used for: 0 = timecode, 1 = live
    /// input (a deck marked live starts as a live deck once the input runs).
    #[serde(
        serialize_with = "per_deck::ser_modes",
        deserialize_with = "per_deck::de_modes"
    )]
    pub sources: [u32; NUM_DECKS],
    /// Input channel (0-based, mono) of the microphone; `None` = no microphone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mic_channel: Option<u32>,
    pub rpm45: bool,
}

/// Per-deck lists in the settings file, tolerant of their length.
mod per_deck {
    use super::NUM_DECKS;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn ser_channels<S: Serializer>(
        v: &[Option<u32>; NUM_DECKS],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        v.iter()
            .map(|c| c.map(|x| x as i64).unwrap_or(-1))
            .collect::<Vec<i64>>()
            .serialize(s)
    }

    pub fn de_channels<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<[Option<u32>; NUM_DECKS], D::Error> {
        let list = Vec::<i64>::deserialize(d)?;
        let mut out: [Option<u32>; NUM_DECKS] = std::array::from_fn(|k| Some(k as u32 * 2));
        for (k, v) in list.into_iter().take(NUM_DECKS).enumerate() {
            out[k] = u32::try_from(v).ok();
        }
        Ok(out)
    }

    pub fn ser_modes<S: Serializer>(v: &[u32; NUM_DECKS], s: S) -> Result<S::Ok, S::Error> {
        v.to_vec().serialize(s)
    }

    pub fn de_modes<'de, D: Deserializer<'de>>(d: D) -> Result<[u32; NUM_DECKS], D::Error> {
        let list = Vec::<u32>::deserialize(d)?;
        let mut out = [1u32; NUM_DECKS];
        for (k, v) in list.into_iter().take(NUM_DECKS).enumerate() {
            out[k] = v.min(2);
        }
        Ok(out)
    }

    pub fn de_bools<'de, D: Deserializer<'de>>(d: D) -> Result<[bool; NUM_DECKS], D::Error> {
        let list = Vec::<bool>::deserialize(d)?;
        let mut out = [false; NUM_DECKS];
        for (k, v) in list.into_iter().take(NUM_DECKS).enumerate() {
            out[k] = v;
        }
        Ok(out)
    }
}

impl Default for TimecodeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: None,
            device: None,
            kind: TimecodeType::Carrier1000,
            channels: std::array::from_fn(|d| Some(d as u32 * 2)),
            invert: [false; NUM_DECKS],
            rpm45: false,
            modes: [1; NUM_DECKS],
            sources: [0; NUM_DECKS],
            mic_channel: None,
        }
    }
}

/// Real-time timecode decoder for one turntable.
#[derive(Debug, Clone)]
pub struct TimecodeDecoder {
    sr: f32,
    carrier: f32,
    invert: bool,
    dc: [f32; 2],
    prev_phase: f32,
    acc_cos: f32,
    acc_sin: f32,
    acc_n: u32,
    block: u32,
    count: u32,
    env: f32,
    speed: f32,
    level_db: f32,
}

/// Below this level (dBFS) the needle is considered lifted / no signal.
const SILENCE_DB: f32 = -48.0;

impl TimecodeDecoder {
    /// Create a decoder.
    pub fn new(sample_rate: u32, kind: TimecodeType, invert: bool, rpm45: bool) -> Self {
        let sr = sample_rate.max(1) as f32;
        Self {
            sr,
            carrier: kind.carrier_hz() * if rpm45 { 1.35 } else { 1.0 },
            invert,
            dc: [0.0; 2],
            prev_phase: 0.0,
            acc_cos: 0.0,
            acc_sin: 0.0,
            acc_n: 0,
            block: (sr / 1000.0).round().max(8.0) as u32, // 1 ms
            count: 0,
            env: 0.0,
            speed: 0.0,
            level_db: -120.0,
        }
    }

    /// Feed one stereo sample.
    #[inline]
    pub fn push(&mut self, l: f32, r: f32) {
        // DC removal (one-pole high-pass ≈ 8 Hz).
        let k = 0.001;
        self.dc[0] += (l - self.dc[0]) * k;
        self.dc[1] += (r - self.dc[1]) * k;
        let (x, y) = (l - self.dc[0], r - self.dc[1]);
        let p2 = x * x + y * y;
        self.env += (p2 - self.env) * 0.002;
        let phase = y.atan2(x);
        let mut d = phase - self.prev_phase;
        if d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        } else if d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        self.prev_phase = phase;
        // Ignore samples from amplitude dips (bit modulation, crackle).
        if p2 > self.env * 0.1 {
            let (s, c) = d.sin_cos();
            self.acc_sin += s;
            self.acc_cos += c;
            self.acc_n += 1;
        }
        self.count += 1;
        if self.count >= self.block {
            self.finish_block();
        }
    }

    fn finish_block(&mut self) {
        self.level_db = 10.0 * (self.env.max(1e-12)).log10();
        // Circular mean of the phase steps: a real carrier turns evenly
        // (high coherence), noise jumps around randomly (low coherence).
        let n = self.acc_n.max(1) as f32;
        let coherence = (self.acc_sin * self.acc_sin + self.acc_cos * self.acc_cos).sqrt() / n;
        let valid = self.level_db > SILENCE_DB && self.acc_n * 2 > self.count && coherence > 0.7;
        if valid {
            let dphi = self.acc_sin.atan2(self.acc_cos);
            let inst = dphi * self.sr / (std::f32::consts::TAU * self.carrier);
            let inst = if self.invert { -inst } else { inst };
            // Fast smoothing (≈3 ms) – responsive enough for scratching.
            self.speed += (inst - self.speed) * 0.35;
        } else {
            // Needle lifted or no signal: stop quickly.
            self.speed *= 0.5;
            if self.speed.abs() < 1e-3 {
                self.speed = 0.0;
            }
        }
        self.acc_sin = 0.0;
        self.acc_cos = 0.0;
        self.acc_n = 0;
        self.count = 0;
    }

    /// Current speed (1.0 = normal, negative = backwards, 0 = stopped).
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// Input level of the carrier in dBFS.
    pub fn level_db(&self) -> f32 {
        self.level_db
    }

    /// Signal quality 0..1 (from the level: −48 dB → 0, −18 dB → 1).
    pub fn quality(&self) -> f32 {
        ((self.level_db - SILENCE_DB) / 30.0).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// Synthesize a quadrature carrier played at `speed`, with noise and
    /// amplitude modulation like real records.
    fn feed(dec: &mut TimecodeDecoder, carrier: f32, speed: f32, secs: f32, amp: f32) {
        let sr = 48_000.0;
        let n = (secs * sr) as usize;
        let mut ph = 0.0f32;
        let mut noise = 0x2468_ace1u32;
        for i in 0..n {
            ph += TAU * carrier * speed / sr;
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let nz = (noise as f32 / u32::MAX as f32 - 0.5) * 0.01;
            let am = if (i / 48) % 7 == 0 { 0.6 } else { 1.0 }; // bit modulation
            dec.push(amp * am * ph.cos() + nz, amp * am * ph.sin() + nz);
        }
    }

    #[test]
    fn decodes_speed_and_direction() {
        for kind in TimecodeType::ALL {
            for speed in [1.0f32, 1.08, 0.5, -1.0, 2.5, 0.1] {
                let mut d = TimecodeDecoder::new(48_000, kind, false, false);
                feed(&mut d, kind.carrier_hz(), speed, 0.2, 0.3);
                assert!(
                    (d.speed() - speed).abs() < 0.01 * speed.abs().max(0.2),
                    "{kind:?} {speed}: got {}",
                    d.speed()
                );
            }
        }
    }

    #[test]
    fn invert_flips_direction() {
        let mut d = TimecodeDecoder::new(48_000, TimecodeType::Carrier2000, true, false);
        feed(&mut d, 2000.0, 1.0, 0.2, 0.3);
        assert!((d.speed() + 1.0).abs() < 0.01);
    }

    #[test]
    fn needle_lift_stops() {
        let mut d = TimecodeDecoder::new(48_000, TimecodeType::Carrier1000, false, false);
        feed(&mut d, 1000.0, 1.0, 0.2, 0.3);
        assert!(d.quality() > 0.5);
        feed(&mut d, 1000.0, 1.0, 0.3, 0.0001); // silence
        assert_eq!(d.speed(), 0.0);
        assert!(d.quality() < 0.1);
    }

    #[test]
    fn reacts_quickly_for_scratching() {
        let mut d = TimecodeDecoder::new(48_000, TimecodeType::Carrier1000, false, false);
        feed(&mut d, 1000.0, 1.0, 0.1, 0.3);
        feed(&mut d, 1000.0, -2.0, 0.015, 0.3); // 15 ms backwards
        assert!(d.speed() < -1.8, "{}", d.speed());
    }

    #[test]
    fn rpm45_scales_carrier() {
        let mut d = TimecodeDecoder::new(48_000, TimecodeType::Carrier1000, false, true);
        feed(&mut d, 1350.0, 1.0, 0.2, 0.3);
        assert!((d.speed() - 1.0).abs() < 0.01);
    }
}
