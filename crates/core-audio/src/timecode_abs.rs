//! Timecode vinyl – **absolute** position (the bit stream in the carrier).
//!
//! Besides the speed (see [`crate::timecode`]) a control record carries its
//! *position*: every carrier cycle holds one bit, coded as a high or a low
//! amplitude. The bits come from a linear feedback shift register (LFSR)
//! running along the groove. Any `bits` consecutive bits occur only once on
//! the record, so a window of that many bits names the place on the record.
//! A lookup table (built once at start, never in the audio callback) maps the
//! window to the cycle number; `cycles / resolution` is the time position.
//!
//! The per-format numbers (width, start value, feedback taps, length, carrier
//! frequency) are taken from the publicly documented descriptions of these
//! control records (the xwax project's timecode notes and Mixxx's vinyl-control
//! documentation). They are plain facts about the signal format – **no code of
//! either project was copied**; the decoder below is our own. The constants
//! could only be checked against the generator in the tests, not against a real
//! record (see `docs/QA.md`).
//!
//! The decoder is allocation-free once built and runs inside the input
//! callback. It validates a position only after several consecutive windows
//! agree with each other, bridges short disturbances by counting cycles, and
//! reports "not valid" otherwise so the caller can fall back to relative mode.

use std::sync::OnceLock;

use crate::timecode::TimecodeType;

/// Parameters of one control-record format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbsFormat {
    /// Width of the LFSR window in bits.
    pub bits: u32,
    /// Register value at the start of the record.
    pub seed: u32,
    /// Feedback taps (the lowest bit is always part of the feedback).
    pub taps: u32,
    /// Number of cycles on the record (start to lead-out).
    pub length: u32,
    /// Cycles after which the lead-out starts (end warning).
    pub safe: u32,
    /// Cycles per second at normal speed (= carrier frequency).
    pub resolution: u32,
}

impl AbsFormat {
    /// Format of a timecode type.
    pub fn of(kind: TimecodeType) -> AbsFormat {
        match kind {
            TimecodeType::Carrier1000 => AbsFormat {
                bits: 20,
                seed: 0x59017,
                taps: 0x361e4,
                length: 712_000,
                safe: 707_000,
                resolution: 1000,
            },
            TimecodeType::Carrier2000 => AbsFormat {
                bits: 23,
                seed: 0x13_4503,
                taps: 0x04_1040,
                length: 1_500_000,
                safe: 1_480_000,
                resolution: 2000,
            },
            TimecodeType::Carrier2000Mk2 => AbsFormat {
                bits: 23,
                seed: 0x32_066c,
                taps: 0x04_1040,
                length: 1_500_000,
                safe: 1_480_000,
                resolution: 2000,
            },
            TimecodeType::Carrier1300 => AbsFormat {
                bits: 20,
                seed: 0x22c90,
                taps: 0x0_0008,
                length: 950_000,
                safe: 920_000,
                resolution: 1300,
            },
        }
    }

    fn mask(&self) -> u32 {
        ((1u64 << self.bits) - 1) as u32
    }

    /// Next register value (the new bit enters at the top).
    #[inline]
    fn step(&self, s: u32) -> u32 {
        let x = (s & (self.taps | 1)).count_ones() & 1;
        (s >> 1) | (x << (self.bits - 1))
    }

    /// Recording length in seconds at normal speed.
    pub fn seconds(&self) -> f64 {
        self.length as f64 / self.resolution as f64
    }
}

/// "Window not on the record".
const NONE: u32 = u32::MAX;

/// Lookup table window → cycle number for one format.
pub struct AbsTable {
    fmt: AbsFormat,
    pos: Vec<u32>,
    /// Duplicate windows found while building (0 for a proper format).
    pub duplicates: u32,
}

impl AbsTable {
    /// Build the table (about 8 M steps for the largest format – do this at
    /// start, not in the audio thread).
    pub fn build(fmt: AbsFormat) -> AbsTable {
        let mut pos = vec![NONE; 1usize << fmt.bits];
        let mut s = fmt.seed & fmt.mask();
        let mut duplicates = 0;
        for n in 0..=fmt.length {
            let slot = &mut pos[s as usize];
            if *slot == NONE {
                *slot = n;
            } else {
                duplicates += 1;
            }
            s = fmt.step(s);
        }
        AbsTable {
            fmt,
            pos,
            duplicates,
        }
    }

    /// The shared table of a timecode type (built on first use).
    pub fn shared(kind: TimecodeType) -> &'static AbsTable {
        static T: [OnceLock<AbsTable>; 4] = [
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
            OnceLock::new(),
        ];
        let i = match kind {
            TimecodeType::Carrier1000 => 0,
            TimecodeType::Carrier2000 => 1,
            TimecodeType::Carrier2000Mk2 => 2,
            TimecodeType::Carrier1300 => 3,
        };
        T[i].get_or_init(|| AbsTable::build(AbsFormat::of(kind)))
    }

    /// Format of this table.
    pub fn format(&self) -> AbsFormat {
        self.fmt
    }

    #[inline]
    fn lookup(&self, window: u32) -> Option<u32> {
        match self.pos.get(window as usize) {
            Some(&p) if p != NONE => Some(p),
            _ => None,
        }
    }
}

/// Consecutive agreeing windows before a position counts as valid.
const AGREE: u32 = 4;
/// Hysteresis of the cycle boundary (turns) against jitter at a boundary.
const HYST: f32 = 0.15;
/// Cycles a valid position is carried on without confirmation (on top of the
/// register width) before it is dropped.
const COAST_EXTRA: u32 = 8;

/// One reading of the decoder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbsReading {
    /// Position on the record in cycles (boundary index), `None` = unknown.
    pub cycles: Option<i64>,
    /// Position in seconds at normal speed.
    pub seconds: Option<f64>,
    /// 0..1 confidence (1 = confirmed every cycle).
    pub quality: f32,
}

/// Real-time absolute position decoder for one turntable.
pub struct AbsDecoder {
    table: &'static AbsTable,
    fmt: AbsFormat,
    invert: bool,
    sr: f32,
    dc: [f32; 2],
    prev_phase: f32,
    have_prev: bool,
    env: f32,
    silent: u32,
    /// Phase inside the current cycle (turns, 0 = boundary).
    cyc: f32,
    amp_sum: f32,
    amp_n: u32,
    hi: f32,
    lo: f32,
    last_dir: i8,
    seen: u32,
    skip: u32,
    state: u32,
    filled: u32,
    prev_cand: Option<i64>,
    cand_agree: u32,
    valid: bool,
    position: i64,
    miss: u32,
}

impl AbsDecoder {
    /// Create a decoder (builds the lookup table on first use – call this
    /// outside the audio callback).
    pub fn new(sample_rate: u32, kind: TimecodeType, invert: bool) -> Self {
        let table = AbsTable::shared(kind);
        Self {
            table,
            fmt: table.format(),
            invert,
            sr: sample_rate.max(1) as f32,
            dc: [0.0; 2],
            prev_phase: 0.0,
            have_prev: false,
            env: 0.0,
            silent: 0,
            cyc: 0.0,
            amp_sum: 0.0,
            amp_n: 0,
            hi: 0.0,
            lo: 0.0,
            last_dir: 0,
            seen: 0,
            skip: 1,
            state: 0,
            filled: 0,
            prev_cand: None,
            cand_agree: 0,
            valid: false,
            position: 0,
            miss: 0,
        }
    }

    /// Forget everything (needle lifted).
    fn reset(&mut self) {
        self.have_prev = false;
        self.cyc = 0.0;
        self.amp_sum = 0.0;
        self.amp_n = 0;
        self.hi = 0.0;
        self.lo = 0.0;
        self.last_dir = 0;
        self.seen = 0;
        self.skip = 1;
        self.state = 0;
        self.filled = 0;
        self.prev_cand = None;
        self.cand_agree = 0;
        self.valid = false;
        self.miss = 0;
    }

    /// Feed one stereo sample.
    #[inline]
    pub fn push(&mut self, l: f32, r: f32) {
        let k = 0.001;
        self.dc[0] += (l - self.dc[0]) * k;
        self.dc[1] += (r - self.dc[1]) * k;
        let (x, y) = (l - self.dc[0], r - self.dc[1]);
        let p2 = x * x + y * y;
        self.env += (p2 - self.env) * 0.002;
        // Needle lifted: a quiet input for 10 ms drops the state.
        if p2 < 1.6e-5 {
            self.silent += 1;
            if self.silent as f32 > self.sr * 0.01 {
                self.reset();
            }
            return;
        }
        self.silent = 0;
        let phase = y.atan2(x);
        if !self.have_prev {
            self.prev_phase = phase;
            self.have_prev = true;
            let t = phase / std::f32::consts::TAU;
            self.cyc = (if self.invert { -t } else { t }).rem_euclid(1.0);
            return;
        }
        let mut d = phase - self.prev_phase;
        if d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        } else if d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        self.prev_phase = phase;
        // Crackle / dropouts: don't let tiny samples steer the phase.
        if p2 < self.env * 0.1 {
            return;
        }
        let d = if self.invert { -d } else { d };
        self.cyc += d / std::f32::consts::TAU;
        // The amplitude is read in the middle of the cycle (a bit's amplitude
        // step is assumed to sit at carrier phase 0 – to be confirmed with
        // real vinyl, see docs/QA.md).
        if (0.25..0.75).contains(&self.cyc) {
            self.amp_sum += p2.sqrt();
            self.amp_n += 1;
        }
        if self.cyc >= 1.0 + HYST {
            self.cyc -= 1.0;
            self.cycle_done(1);
        } else if self.cyc < -HYST {
            self.cyc += 1.0;
            self.cycle_done(-1);
        }
    }

    /// One carrier cycle has been completed in direction `dir`.
    fn cycle_done(&mut self, dir: i8) {
        if self.amp_n == 0 {
            self.amp_sum = 0.0;
            self.break_window();
            if self.valid {
                self.position += dir as i64;
            }
            self.coast();
            return;
        }
        let amp = self.amp_sum / self.amp_n as f32;
        self.amp_sum = 0.0;
        self.amp_n = 0;
        if self.valid {
            self.position += dir as i64;
        }
        if dir != self.last_dir {
            // Turned around (or first cycle): this cycle is partly the other
            // way round and the window is no longer in order.
            self.last_dir = dir;
            self.filled = 0;
            self.state = 0;
            self.prev_cand = None;
            self.cand_agree = 0;
            self.skip = 1;
        }
        // Amplitude trackers: slow decay towards the current value.
        if self.hi <= 0.0 {
            self.hi = amp;
            self.lo = amp;
        }
        self.seen = self.seen.saturating_add(1);
        if self.seen > 2 * self.fmt.bits && amp > self.hi * 1.4 {
            // Far louder than any bit so far: a disturbance, not data.
            self.break_window();
            self.coast();
            return;
        }
        let rate = if self.seen < 3 * self.fmt.bits {
            0.0
        } else {
            0.01
        };
        if amp > self.hi {
            self.hi = amp;
        } else {
            self.hi += (amp - self.hi) * rate;
        }
        if amp < self.lo {
            self.lo = amp;
        } else {
            self.lo += (amp - self.lo) * rate;
        }
        if self.skip > 0 {
            self.skip -= 1;
            self.coast();
            return;
        }
        let thr = (self.hi + self.lo) * 0.5;
        if self.hi - self.lo < 0.2 * self.hi || (amp - thr).abs() < 0.06 * self.hi {
            // No visible modulation or an undecidable cycle: the window is
            // not trustworthy (this also keeps a wrong threshold from
            // producing look-alike low-weight windows).
            self.break_window();
            self.coast();
            return;
        }
        let bit = u32::from(amp > thr);
        let bits = self.fmt.bits;
        if dir > 0 {
            self.state = (self.state >> 1) | (bit << (bits - 1));
        } else {
            self.state = ((self.state << 1) & self.fmt.mask()) | bit;
        }
        if self.filled < bits {
            self.filled += 1;
            if self.filled < bits {
                self.coast();
                return;
            }
        }
        let cand = self.table.lookup(self.state).map(|p| {
            if dir > 0 {
                p as i64
            } else {
                p as i64 - bits as i64
            }
        });
        match (cand, self.prev_cand) {
            (Some(c), Some(p)) if c == p + dir as i64 => self.cand_agree += 1,
            _ => self.cand_agree = 0,
        }
        self.prev_cand = cand;
        // A far-off candidate while a position is held needs much more proof
        // than a candidate near it (no false jumps).
        let need = match cand {
            Some(c) if self.valid && (c - self.position).abs() > 8 => 6 * AGREE,
            _ => AGREE,
        };
        if let (true, Some(c)) = (self.cand_agree >= need, cand) {
            self.position = c;
            self.valid = true;
            self.miss = 0;
        } else {
            self.coast();
        }
    }

    fn break_window(&mut self) {
        self.filled = 0;
        self.state = 0;
        self.prev_cand = None;
        self.cand_agree = 0;
    }

    /// No confirmation this cycle: keep a valid position for a while.
    fn coast(&mut self) {
        if self.valid {
            self.miss += 1;
            if self.miss > self.fmt.bits + COAST_EXTRA {
                self.valid = false;
            }
        }
    }

    /// Is a confirmed position available?
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// Latest position and confidence.
    pub fn reading(&self) -> AbsReading {
        if self.valid {
            let c = self.position;
            AbsReading {
                cycles: Some(c),
                seconds: Some(c as f64 / self.fmt.resolution as f64),
                quality: (1.0 - self.miss as f32 / (self.fmt.bits + COAST_EXTRA) as f32)
                    .clamp(0.0, 1.0),
            }
        } else {
            AbsReading {
                cycles: None,
                seconds: None,
                quality: (self.cand_agree as f32 / AGREE as f32 * 0.5).min(0.5),
            }
        }
    }

    /// Format in use.
    pub fn format(&self) -> AbsFormat {
        self.fmt
    }
}

/// Signal generator for tests: a control record at a known position.
#[cfg(test)]
pub mod testgen {
    use super::*;

    /// Plays a synthetic record.
    pub struct Generator {
        pub fmt: AbsFormat,
        bits: Vec<u8>,
        /// Position in cycles (fractional).
        pub pos: f64,
        sr: f64,
        /// Amplitude of a low bit relative to a high bit.
        pub low: f32,
    }

    impl Generator {
        pub fn new(kind: TimecodeType, sr: u32) -> Generator {
            let fmt = AbsFormat::of(kind);
            let mut bits = Vec::with_capacity(fmt.length as usize + 1);
            let mut s = fmt.seed & fmt.mask();
            for _ in 0..=fmt.length {
                s = fmt.step(s);
                bits.push((s >> (fmt.bits - 1)) as u8 & 1);
            }
            Generator {
                fmt,
                bits,
                pos: 0.0,
                sr: sr as f64,
                low: 0.55,
            }
        }

        /// Next sample at `speed` (1.0 = normal).
        pub fn next(&mut self, speed: f64) -> (f32, f32) {
            self.pos += speed * self.fmt.resolution as f64 / self.sr;
            let k = self.pos.floor().max(0.0) as usize;
            let bit = self.bits.get(k).copied().unwrap_or(1);
            let a = if bit == 1 { 1.0 } else { self.low };
            let ph = self.pos.fract() * std::f64::consts::TAU;
            (a * ph.cos() as f32 * 0.5, a * ph.sin() as f32 * 0.5)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testgen::Generator;
    use super::*;

    const SR: u32 = 48_000;
    const KINDS: [TimecodeType; 4] = [
        TimecodeType::Carrier1000,
        TimecodeType::Carrier2000,
        TimecodeType::Carrier2000Mk2,
        TimecodeType::Carrier1300,
    ];

    /// Small deterministic noise.
    struct Rng(u32);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        }
    }

    fn run(
        dec: &mut AbsDecoder,
        g: &mut Generator,
        speed: f64,
        secs: f64,
        noise: f32,
        rng: &mut Rng,
    ) {
        for _ in 0..(secs * SR as f64) as usize {
            let (l, r) = g.next(speed);
            dec.push(l + noise * rng.next(), r + noise * rng.next());
        }
    }

    #[test]
    fn tables_are_unique_for_every_format() {
        for k in KINDS {
            let t = AbsTable::shared(k);
            assert_eq!(t.duplicates, 0, "{k:?}: register repeats on the record");
        }
    }

    #[test]
    fn finds_position_within_100_ms() {
        for k in KINDS {
            let mut g = Generator::new(k, SR);
            g.pos = 123_456.3;
            let mut d = AbsDecoder::new(SR, k, false);
            let mut rng = Rng(1);
            run(&mut d, &mut g, 1.0, 0.1, 0.0, &mut rng);
            let c = d
                .reading()
                .cycles
                .unwrap_or_else(|| panic!("{k:?}: not valid after 100 ms"));
            assert!(
                (c - g.pos.floor() as i64).abs() <= 1,
                "{k:?}: {c} vs {}",
                g.pos
            );
        }
    }

    #[test]
    fn plays_backwards() {
        for k in KINDS {
            let mut g = Generator::new(k, SR);
            g.pos = 300_000.4;
            let mut d = AbsDecoder::new(SR, k, false);
            let mut rng = Rng(2);
            run(&mut d, &mut g, -1.0, 0.15, 0.0, &mut rng);
            let c = d
                .reading()
                .cycles
                .unwrap_or_else(|| panic!("{k:?}: not valid backwards"));
            assert!(
                (c - g.pos.floor() as i64).abs() <= 1,
                "{k:?}: {c} vs {}",
                g.pos
            );
        }
    }

    #[test]
    fn tolerates_noise_and_speed_deviation() {
        for k in KINDS {
            for speed in [0.9, 1.1, 1.0] {
                let mut g = Generator::new(k, SR);
                g.pos = 50_000.0;
                let mut d = AbsDecoder::new(SR, k, false);
                let mut rng = Rng(3);
                run(&mut d, &mut g, speed, 0.3, 0.03, &mut rng);
                let c = d
                    .reading()
                    .cycles
                    .unwrap_or_else(|| panic!("{k:?} x{speed}: not valid"));
                assert!(
                    (c - g.pos.floor() as i64).abs() <= 1,
                    "{k:?} x{speed}: {c} vs {}",
                    g.pos
                );
            }
        }
    }

    #[test]
    fn inverted_wiring_is_handled() {
        let k = TimecodeType::Carrier1000;
        let mut g = Generator::new(k, SR);
        g.pos = 10_000.0;
        let mut d = AbsDecoder::new(SR, k, true);
        let mut rng = Rng(4);
        // Wires swapped: feed R and L the other way round.
        for _ in 0..(0.2 * SR as f64) as usize {
            let (l, r) = g.next(1.0);
            d.push(l, -r);
        }
        let _ = &mut rng;
        let c = d.reading().cycles.expect("valid with swapped wires");
        assert!((c - g.pos.floor() as i64).abs() <= 1);
    }

    #[test]
    fn needle_lift_and_redrop_elsewhere() {
        let k = TimecodeType::Carrier2000;
        let mut g = Generator::new(k, SR);
        let mut d = AbsDecoder::new(SR, k, false);
        let mut rng = Rng(5);
        g.pos = 200_000.0;
        run(&mut d, &mut g, 1.0, 0.2, 0.0, &mut rng);
        assert!(d.is_valid());
        // Needle up: silence.
        for _ in 0..(0.1 * SR as f64) as usize {
            d.push(0.0, 0.0);
        }
        assert!(!d.is_valid(), "silence must drop the position");
        // Down again at a different place.
        g.pos = 900_000.0;
        run(&mut d, &mut g, 1.0, 0.1, 0.0, &mut rng);
        let c = d.reading().cycles.expect("re-acquired");
        assert!((c - g.pos.floor() as i64).abs() <= 1);
    }

    #[test]
    fn disturbance_causes_no_false_jump() {
        let k = TimecodeType::Carrier1000;
        let mut g = Generator::new(k, SR);
        g.pos = 400_000.0;
        let mut d = AbsDecoder::new(SR, k, false);
        let mut rng = Rng(6);
        run(&mut d, &mut g, 1.0, 0.2, 0.0, &mut rng);
        assert!(d.is_valid());
        let mut worst = 0i64;
        // Bursts of loud noise (dust, thump) in between.
        for burst in 0..6 {
            for _ in 0..(0.004 * SR as f64) as usize {
                let (l, r) = g.next(1.0);
                d.push(l + 0.6 * rng.next(), r + 0.6 * rng.next());
                if let Some(c) = d.reading().cycles {
                    let e = (c - g.pos.floor() as i64).abs();

                    worst = worst.max(e);
                }
            }
            for _ in 0..(0.12 * SR as f64) as usize {
                let (l, r) = g.next(1.0);
                d.push(l, r);
                if let Some(c) = d.reading().cycles {
                    let e = (c - g.pos.floor() as i64).abs();
                    worst = worst.max(e);
                }
            }
            let _ = burst;
        }
        assert!(worst <= 6, "position jumped by {worst} cycles");
        let c = d.reading().cycles.expect("valid again");
        assert!((c - g.pos.floor() as i64).abs() <= 1);
    }

    #[test]
    fn direction_change_keeps_position() {
        let k = TimecodeType::Carrier1300;
        let mut g = Generator::new(k, SR);
        g.pos = 100_000.0;
        let mut d = AbsDecoder::new(SR, k, false);
        let mut rng = Rng(7);
        run(&mut d, &mut g, 1.0, 0.2, 0.0, &mut rng);
        run(&mut d, &mut g, -1.0, 0.2, 0.0, &mut rng);
        let c = d.reading().cycles.expect("valid after turning");
        assert!((c - g.pos.floor() as i64).abs() <= 2, "{c} vs {}", g.pos);
    }
}
