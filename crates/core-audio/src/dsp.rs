//! Real-time safe DSP building blocks.
//!
//! Nothing in here allocates after construction; all state lives in fixed
//! fields or buffers created up front.

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

// ---------------------------------------------------------------------------
// Parameter mapping and curves
// ---------------------------------------------------------------------------

/// Convert decibels to a linear gain.
#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Convert a linear gain to decibels (−∞ is clamped to −120 dB).
#[inline]
pub fn gain_to_db(g: f32) -> f32 {
    20.0 * g.max(1e-6).log10()
}

/// EQ knob (0..1, 0.5 = flat) → linear band gain.
///
/// The upper half boosts up to +6 dB, the lower half cuts down to −∞ at the
/// left stop (full kill, like an isolator).
pub fn eq_knob_to_gain(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v >= 0.5 {
        db_to_gain((v - 0.5) / 0.5 * 6.0)
    } else if v <= 0.001 {
        0.0
    } else {
        let t = (0.5 - v) / 0.5;
        db_to_gain(-60.0 * t * t)
    }
}

/// Inverse of [`eq_knob_to_gain`] (used to show knob positions).
pub fn eq_gain_to_knob(g: f32) -> f32 {
    if g <= 0.0 {
        return 0.0;
    }
    let db = gain_to_db(g);
    if db >= 0.0 {
        0.5 + (db / 6.0).min(1.0) * 0.5
    } else {
        let t = (-db / 60.0).sqrt().min(1.0);
        0.5 - t * 0.5
    }
}

/// Trim knob (0..1, 0.5 = 0 dB) → linear gain, ±12 dB.
pub fn trim_knob_to_gain(v: f32) -> f32 {
    db_to_gain((v.clamp(0.0, 1.0) - 0.5) * 24.0)
}

/// Inverse of [`trim_knob_to_gain`].
pub fn trim_gain_to_knob(g: f32) -> f32 {
    (gain_to_db(g) / 24.0 + 0.5).clamp(0.0, 1.0)
}

/// Channel fader position (0..1) → linear gain. Audio-taper (cubic) curve.
pub fn channel_fader_gain(pos: f32) -> f32 {
    let p = pos.clamp(0.0, 1.0);
    p * p * p.sqrt()
}

/// Gain of one crossfader side.
///
/// * `x` – distance from this side: 0 = fader fully on this side, 1 = fully
///   on the other side.
/// * `curve` – 0 = linear (−6 dB in the centre), 0.5 = constant power
///   (−3 dB), 1 = sharp "scratch" cut (full level until the very edge).
pub fn crossfader_side_gain(x: f32, curve: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let c = curve.clamp(0.0, 1.0);
    if c <= 0.5 {
        let t = c / 0.5;
        let lin = 1.0 - x;
        let pow = (x * FRAC_PI_2).cos();
        lin + (pow - lin) * t
    } else {
        // Plateau of full level that widens up to 95 % of the travel.
        let w = (c - 0.5) / 0.5 * 0.95;
        if x <= w {
            1.0
        } else {
            (((x - w) / (1.0 - w)) * FRAC_PI_2).cos()
        }
    }
}

/// Gains for the left (A) and right (B) side for a crossfader position
/// −1 (A) … +1 (B).
pub fn crossfader_gains(position: f32, curve: f32) -> (f32, f32) {
    let p = (position.clamp(-1.0, 1.0) + 1.0) * 0.5; // 0 = A, 1 = B
    (
        crossfader_side_gain(p, curve),
        crossfader_side_gain(1.0 - p, curve),
    )
}

// ---------------------------------------------------------------------------
// Smoothing
// ---------------------------------------------------------------------------

/// One-pole parameter smoother (≈ 10 ms) that removes zipper noise.
#[derive(Debug, Clone, Copy)]
pub struct Smoother {
    value: f32,
    coef: f32,
}

impl Smoother {
    /// Create a smoother with a time constant in milliseconds.
    pub fn new(initial: f32, ms: f32, sample_rate: f32) -> Self {
        Self {
            value: initial,
            coef: (-1.0 / (ms * 0.001 * sample_rate).max(1.0)).exp(),
        }
    }
    /// Advance one sample towards `target`.
    #[inline]
    pub fn next(&mut self, target: f32) -> f32 {
        self.value = target + (self.value - target) * self.coef;
        self.value
    }
    /// Current value.
    pub fn value(&self) -> f32 {
        self.value
    }
    /// Jump to a value.
    pub fn reset(&mut self, v: f32) {
        self.value = v;
    }
}

// ---------------------------------------------------------------------------
// Biquad
// ---------------------------------------------------------------------------

/// Biquad coefficients (normalised, a0 = 1).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BiquadCoefs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoefs {
    fn from_raw(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
    /// RBJ low-pass.
    pub fn lowpass(fc: f32, q: f32, sr: f32) -> Self {
        let w = TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        Self::from_raw(
            (1.0 - c) / 2.0,
            1.0 - c,
            (1.0 - c) / 2.0,
            1.0 + alpha,
            -2.0 * c,
            1.0 - alpha,
        )
    }
    /// RBJ high-pass.
    pub fn highpass(fc: f32, q: f32, sr: f32) -> Self {
        let w = TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        Self::from_raw(
            (1.0 + c) / 2.0,
            -(1.0 + c),
            (1.0 + c) / 2.0,
            1.0 + alpha,
            -2.0 * c,
            1.0 - alpha,
        )
    }
    /// RBJ low shelf (`db` gain below `fc`, slope 1).
    pub fn low_shelf(fc: f32, db: f32, sr: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / 2.0 * 2f32.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        Self::from_raw(
            a * ((a + 1.0) - (a - 1.0) * c + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - sa),
            (a + 1.0) + (a - 1.0) * c + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - sa,
        )
    }
    /// RBJ high shelf (`db` gain above `fc`, slope 1).
    pub fn high_shelf(fc: f32, db: f32, sr: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / 2.0 * 2f32.sqrt();
        let sa = 2.0 * a.sqrt() * alpha;
        Self::from_raw(
            a * ((a + 1.0) + (a - 1.0) * c + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - sa),
            (a + 1.0) - (a - 1.0) * c + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - sa,
        )
    }
    /// RBJ peaking EQ (`db` at `fc`, quality `q`).
    pub fn peaking(fc: f32, q: f32, db: f32, sr: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        Self::from_raw(
            1.0 + alpha * a,
            -2.0 * c,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * c,
            1.0 - alpha / a,
        )
    }
    /// RBJ all-pass.
    pub fn allpass(fc: f32, q: f32, sr: f32) -> Self {
        let w = TAU * fc / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        Self::from_raw(
            1.0 - alpha,
            -2.0 * c,
            1.0 + alpha,
            1.0 + alpha,
            -2.0 * c,
            1.0 - alpha,
        )
    }
}

/// Stereo biquad state (transposed direct form II).
#[derive(Debug, Clone, Copy, Default)]
pub struct Biquad {
    c: BiquadCoefs,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Biquad {
    /// Create with coefficients.
    pub fn new(c: BiquadCoefs) -> Self {
        Self {
            c,
            ..Default::default()
        }
    }
    /// Process one sample of channel `ch`.
    #[inline]
    pub fn process(&mut self, ch: usize, x: f32) -> f32 {
        let c = &self.c;
        let y = c.b0 * x + self.z1[ch];
        self.z1[ch] = c.b1 * x - c.a1 * y + self.z2[ch];
        self.z2[ch] = c.b2 * x - c.a2 * y;
        y
    }
    /// Clear the state.
    pub fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }
    /// New coefficients, keeping the state (for slowly changing filters).
    pub fn set_coefs(&mut self, c: BiquadCoefs) {
        self.c = c;
    }
}

// ---------------------------------------------------------------------------
// EQ models
// ---------------------------------------------------------------------------

/// How the three EQ knobs of a channel sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EqModel {
    /// Isolator: three bands split by Linkwitz-Riley crossovers, each down
    /// to a full kill at the left stop (+6 dB at the right stop).
    #[default]
    Isolator = 0,
    /// Classic DJ-mixer EQ: low shelf, mid peak, high shelf with gentle
    /// curves, +6 dB … −26 dB.
    Classic = 1,
    /// Two bands (bass and treble shelves, the mid knob does nothing),
    /// +6 dB … −26 dB.
    TwoBand = 2,
}

impl EqModel {
    /// All models in display order.
    pub const ALL: [EqModel; 3] = [EqModel::Isolator, EqModel::Classic, EqModel::TwoBand];

    /// Decode from the stored integer.
    pub fn from_u32(v: u32) -> Self {
        Self::ALL.get(v as usize).copied().unwrap_or_default()
    }

    /// Stable id (config, MCP).
    pub fn id(self) -> &'static str {
        match self {
            EqModel::Isolator => "isolator",
            EqModel::Classic => "classic",
            EqModel::TwoBand => "two_band",
        }
    }

    /// Parse an id.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// Cut at the left stop of the shelving models (dB).
pub const SHELF_MIN_DB: f32 = -26.0;
/// Boost at the right stop (dB).
pub const SHELF_MAX_DB: f32 = 6.0;

/// Knob position 0..1 (0.5 = flat) → gain of a shelving model in dB.
pub fn shelf_knob_to_db(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v >= 0.5 {
        (v - 0.5) / 0.5 * SHELF_MAX_DB
    } else {
        (0.5 - v) / 0.5 * SHELF_MIN_DB
    }
}

/// Shelf/peak EQ of the classic and two-band models. Coefficients follow
/// smoothed dB values (recomputed every 16 samples while they move); with
/// every band at 0 dB and settled it is bypassed exactly.
#[derive(Debug, Clone)]
pub struct ShelfEq {
    sr: f32,
    /// Corner frequencies: low shelf, mid peak, high shelf.
    freqs: [f32; 3],
    /// Quality of the mid peak.
    q: f32,
    bands: [Biquad; 3],
    cur_db: [f32; 3],
    coef_db: [f32; 3],
    /// Smoothing per 16-sample step.
    k: f32,
    counter: u32,
}

impl ShelfEq {
    /// Classic club-mixer curves (low 80 Hz, mid 1 kHz, high 12 kHz).
    pub fn classic(sr: f32) -> Self {
        Self::new(sr, [80.0, 1_000.0, 12_000.0], 0.6)
    }

    /// Two-band curves (bass below 250 Hz, treble above 3 kHz).
    pub fn two_band(sr: f32) -> Self {
        Self::new(sr, [250.0, 1_000.0, 3_000.0], 0.6)
    }

    fn new(sr: f32, freqs: [f32; 3], q: f32) -> Self {
        let mut s = Self {
            sr,
            freqs,
            q,
            bands: [Biquad::default(); 3],
            cur_db: [0.0; 3],
            coef_db: [f32::NAN; 3],
            // ≈ 15 ms time constant at 16-sample steps.
            k: 1.0 - (-16.0 / (0.015 * sr)).exp(),
            counter: 0,
        };
        s.update();
        s
    }

    fn update(&mut self) {
        for i in 0..3 {
            if (self.cur_db[i] - self.coef_db[i]).abs() > 1e-4 || self.coef_db[i].is_nan() {
                let (f, db, sr) = (self.freqs[i], self.cur_db[i], self.sr);
                let c = match i {
                    0 => BiquadCoefs::low_shelf(f, db, sr),
                    1 => BiquadCoefs::peaking(f, self.q, db, sr),
                    _ => BiquadCoefs::high_shelf(f, db, sr),
                };
                self.bands[i].set_coefs(c);
                self.coef_db[i] = db;
            }
        }
    }

    /// Flat and settled: nothing to do.
    pub fn is_flat(&self) -> bool {
        self.cur_db == [0.0; 3]
    }

    /// Process one frame towards the band gains `target_db`.
    #[inline]
    pub fn process(&mut self, frame: &mut [f32; 2], target_db: [f32; 3]) {
        if self.counter == 0 {
            for (c, t) in self.cur_db.iter_mut().zip(target_db) {
                *c += (t - *c) * self.k;
                if (*c - t).abs() < 0.005 {
                    *c = t;
                }
            }
            self.update();
        }
        self.counter = (self.counter + 1) % 16;
        if self.is_flat() && target_db == [0.0; 3] {
            // Keep the state quiet so a later start is clean.
            for b in &mut self.bands {
                b.reset();
            }
            return;
        }
        for (ch, s) in frame.iter_mut().enumerate() {
            let mut x = *s;
            for b in &mut self.bands {
                x = b.process(ch, x);
            }
            *s = x;
        }
    }
}

// ---------------------------------------------------------------------------
// Three-band isolator EQ
// ---------------------------------------------------------------------------

/// Crossover frequencies of the three-band EQ.
pub const EQ_LOW_MID_HZ: f32 = 250.0;
/// Crossover between mid and high band.
pub const EQ_MID_HIGH_HZ: f32 = 2500.0;

/// Three-band isolator built from Linkwitz-Riley (LR4) crossovers.
///
/// The low band passes an all-pass at the upper crossover so that all three
/// bands sum to a flat magnitude response when every gain is 1, and a band at
/// gain 0 is a true kill.
#[derive(Debug, Clone)]
pub struct ThreeBandEq {
    lp1: [Biquad; 2],
    hp1: [Biquad; 2],
    lp2: [Biquad; 2],
    hp2: [Biquad; 2],
    ap: Biquad,
    gains: [Smoother; 3],
}

impl ThreeBandEq {
    /// Create for a sample rate.
    pub fn new(sr: f32) -> Self {
        let q = FRAC_1_SQRT_2;
        let lp1 = Biquad::new(BiquadCoefs::lowpass(EQ_LOW_MID_HZ, q, sr));
        let hp1 = Biquad::new(BiquadCoefs::highpass(EQ_LOW_MID_HZ, q, sr));
        let lp2 = Biquad::new(BiquadCoefs::lowpass(EQ_MID_HIGH_HZ, q, sr));
        let hp2 = Biquad::new(BiquadCoefs::highpass(EQ_MID_HIGH_HZ, q, sr));
        Self {
            lp1: [lp1; 2],
            hp1: [hp1; 2],
            lp2: [lp2; 2],
            hp2: [hp2; 2],
            ap: Biquad::new(BiquadCoefs::allpass(EQ_MID_HIGH_HZ, q, sr)),
            gains: [Smoother::new(1.0, 15.0, sr); 3],
        }
    }

    /// Process a stereo frame in place. `targets` are the linear band gains.
    #[inline]
    pub fn process(&mut self, frame: &mut [f32; 2], targets: [f32; 3]) {
        let gl = self.gains[0].next(targets[0]);
        let gm = self.gains[1].next(targets[1]);
        let gh = self.gains[2].next(targets[2]);
        // The filters always run so that turning a knob is click-free.
        for (ch, s) in frame.iter_mut().enumerate() {
            let x = *s;
            let low = self.lp1[0].process(ch, x);
            let low = self.lp1[1].process(ch, low);
            let low = self.ap.process(ch, low);
            let rest = self.hp1[0].process(ch, x);
            let rest = self.hp1[1].process(ch, rest);
            let mid = self.lp2[0].process(ch, rest);
            let mid = self.lp2[1].process(ch, mid);
            let high = self.hp2[0].process(ch, rest);
            let high = self.hp2[1].process(ch, high);
            *s = low * gl + mid * gm + high * gh;
        }
    }
}

// ---------------------------------------------------------------------------
// State-variable filter (sweep filter and FX filter)
// ---------------------------------------------------------------------------

/// Topology-preserving-transform state-variable filter (Simper/Zavalishin).
/// Stable under fast cutoff modulation, which makes it ideal for sweeps.
#[derive(Debug, Clone, Copy, Default)]
pub struct Svf {
    g: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    ic1: [f32; 2],
    ic2: [f32; 2],
}

/// Output selection of [`Svf::process`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvfMode {
    /// Low-pass.
    Low,
    /// High-pass.
    High,
    /// Band-pass.
    Band,
}

impl Svf {
    /// Update cutoff and resonance.
    #[inline]
    pub fn set(&mut self, fc: f32, q: f32, sr: f32) {
        let fc = fc.clamp(10.0, sr * 0.49);
        self.g = (PI * fc / sr).tan();
        self.k = 1.0 / q.max(0.1);
        self.a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
        self.a2 = self.g * self.a1;
        self.a3 = self.g * self.a2;
    }
    /// Process one sample of channel `ch`.
    #[inline]
    pub fn process(&mut self, ch: usize, x: f32, mode: SvfMode) -> f32 {
        let v3 = x - self.ic2[ch];
        let v1 = self.a1 * self.ic1[ch] + self.a2 * v3;
        let v2 = self.ic2[ch] + self.a2 * self.ic1[ch] + self.a3 * v3;
        self.ic1[ch] = 2.0 * v1 - self.ic1[ch];
        self.ic2[ch] = 2.0 * v2 - self.ic2[ch];
        match mode {
            SvfMode::Low => v2,
            SvfMode::Band => v1,
            SvfMode::High => x - self.k * v1 - v2,
        }
    }
    /// Clear the state.
    pub fn reset(&mut self) {
        self.ic1 = [0.0; 2];
        self.ic2 = [0.0; 2];
    }
}

/// One-knob DJ sweep filter: left = low-pass, right = high-pass, centre = off.
#[derive(Debug, Clone)]
pub struct SweepFilter {
    svf: Svf,
    pos: Smoother,
    sr: f32,
    counter: u32,
    mode: SvfMode,
    wet: f32,
    /// Knob position the coefficients were last computed for.
    last: f32,
}

impl SweepFilter {
    /// Create for a sample rate.
    pub fn new(sr: f32) -> Self {
        Self {
            svf: Svf::default(),
            pos: Smoother::new(0.0, 20.0, sr),
            sr,
            counter: 0,
            mode: SvfMode::Low,
            wet: 0.0,
            last: f32::NAN,
        }
    }

    /// Centred and settled: the filter currently passes the signal unchanged.
    pub fn is_idle(&self) -> bool {
        self.pos.value().abs() < 1e-4 && self.wet <= 0.0
    }

    /// Cutoff frequency for a knob position (−1..1).
    pub fn cutoff_for(pos: f32) -> f32 {
        let a = pos.abs().clamp(0.0, 1.0);
        if pos < 0.0 {
            // 20 kHz → 60 Hz, exponential
            20_000.0 * (60.0f32 / 20_000.0).powf(a)
        } else {
            // 15 Hz → 12 kHz
            15.0 * (12_000.0f32 / 15.0).powf(a)
        }
    }

    /// Process a stereo frame in place.
    #[inline]
    pub fn process(&mut self, frame: &mut [f32; 2], target: f32) {
        let p = self.pos.next(target.clamp(-1.0, 1.0));
        // Coefficients only every 16 samples and only when the knob moved.
        if self.counter == 0 && p != self.last {
            self.last = p;
            let a = p.abs();
            self.mode = if p < 0.0 { SvfMode::Low } else { SvfMode::High };
            let q = 0.75 + 0.6 * a;
            self.svf.set(Self::cutoff_for(p), q, self.sr);
            // Dead zone around the centre with a soft transition.
            self.wet = ((a - 0.02) / 0.06).clamp(0.0, 1.0);
        }
        self.counter = (self.counter + 1) % 16;
        if self.wet <= 0.0 && self.pos.value().abs() < 0.02 {
            // Keep the integrators fed so re-engaging is click-free.
            for (ch, s) in frame.iter().enumerate() {
                self.svf.process(ch, *s, self.mode);
            }
            return;
        }
        for (ch, s) in frame.iter_mut().enumerate() {
            let y = self.svf.process(ch, *s, self.mode);
            *s += (y - *s) * self.wet;
        }
    }
}

// ---------------------------------------------------------------------------
// Keylock: delay-line pitch shifter
// ---------------------------------------------------------------------------

/// Size of the pitch shifter delay line in frames (power of two).
const PS_BUF: usize = 8192;

/// Simple pitch shifter for keylock (when the high-quality stretcher is off).
///
/// The deck plays the track resampled at the tempo ratio (which also shifts
/// the pitch); this shifter transposes by the inverse ratio with overlapping
/// grains (Hann windows, 50 % overlap). Each grain is resampled by `ratio`
/// around its centre, and every grain centre has the **same delay**
/// ([`PitchShifter::latency`]). So the beat timing stays fixed: a transient
/// is off by at most `hop × |ratio − 1|` (≈ 2 ms at ±10 %), and the deck
/// reads the track ahead by the latency to stay on the grid. (The former
/// "rotating tape head" design swept its delay between 0 and 45 ms, which
/// moved the beats of a synced deck by up to ±22 ms.)
#[derive(Debug, Clone)]
pub struct PitchShifter {
    buf: Vec<[f32; 2]>,
    write: usize,
    /// Frames written so far (grain clock).
    n: u64,
    hop: f32,
    latency: f32,
    /// Largest alignment shift of a grain (frames).
    search: f32,
    /// Alignment shift of the grains by parity (even, odd grain index).
    offset: [f32; 2],
}

impl PitchShifter {
    /// Create for a sample rate (hop ≈ 20 ms, grains 40 ms, alignment
    /// ±2.5 ms).
    pub fn new(sr: f32) -> Self {
        let hop = (sr * 0.02).round().clamp(64.0, (PS_BUF / 8) as f32);
        let search = (sr * 0.0025).round().clamp(8.0, hop * 0.25);
        Self {
            buf: vec![[0.0; 2]; PS_BUF],
            write: 0,
            n: 0,
            hop,
            // A grain reaches `hop × |ratio − 1|` (≤ hop) plus its alignment
            // shift into the future of its centre, so the centre is delayed
            // by a little more than that.
            latency: hop + search + 2.0,
            search,
            offset: [0.0; 2],
        }
    }

    /// Alignment of a new grain (WSOLA): the shift within ±`search` whose
    /// start matches the continuation of the running grain best, so the
    /// crossfade does not cancel. Everything compared is already in the
    /// delay line.
    fn align(&self, ratio: f32, old: f32) -> f32 {
        let h = self.hop;
        let k = (h * 0.25) as usize;
        let mut best = (0.0f32, f32::MIN);
        let s = self.search as i32;
        for step in 0..=2 * s {
            // 0, -1, +1, -2, +2, … so ties keep the smallest shift.
            let delta = if step % 2 == 0 {
                -(step / 2)
            } else {
                step / 2 + 1
            } as f32;
            let (mut ab, mut bb) = (0.0f32, 1e-9f32);
            for u in (0..k).step_by(2) {
                let u = u as f32;
                let a = self.read(self.latency - u * (ratio - 1.0) + old);
                let b = self.read(self.latency - (u - h) * (ratio - 1.0) + delta);
                ab += a[0] * b[0] + a[1] * b[1];
                bb += b[0] * b[0] + b[1] * b[1];
            }
            let score = ab / bb.sqrt();
            if score > best.1 + 1e-6 {
                best = (delta, score);
            }
        }
        best.0
    }

    /// Constant delay of the beat timing in frames.
    pub fn latency(&self) -> f32 {
        self.latency
    }

    /// Feed a frame without producing output (pre-roll).
    #[inline]
    pub fn push(&mut self, frame: [f32; 2]) {
        self.buf[self.write] = frame;
        self.write = (self.write + 1) & (PS_BUF - 1);
        self.n += 1;
    }

    #[inline]
    fn read(&self, delay: f32) -> [f32; 2] {
        let pos = self.write as f32 - 1.0 - delay;
        let pos = pos.rem_euclid(PS_BUF as f32);
        let i = pos as usize;
        let frac = pos - i as f32;
        let a = self.buf[i & (PS_BUF - 1)];
        let b = self.buf[(i + 1) & (PS_BUF - 1)];
        [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac]
    }

    /// Process one stereo frame; `ratio` is the pitch factor (0.5..2).
    #[inline]
    pub fn process(&mut self, frame: &mut [f32; 2], ratio: f32) {
        self.push(*frame);
        let ratio = ratio.clamp(0.5, 2.0);
        let h = self.hop;
        // Position of the current frame inside the hop; two grains overlap:
        // one in its first half (u < h), one in its second half.
        let idx = self.n - 1;
        let grain = idx / h as u64;
        let ph = (idx % h as u64) as f32;
        if ph == 0.0 {
            // A new grain starts: align it to the running one.
            let old = self.offset[((grain + 1) & 1) as usize];
            self.offset[(grain & 1) as usize] = self.align(ratio, old);
        }
        let mut o = [0.0f32; 2];
        for j in 0..2u64 {
            let u = ph + j as f32 * h; // 0..2h inside the grain
            let w = 0.5 - 0.5 * (TAU * u / (2.0 * h)).cos();
            // The grain centre (u = h) is delayed by `latency` plus its small
            // alignment shift.
            let off = self.offset[((grain + j) & 1) as usize];
            let d = self.latency - (u - h) * (ratio - 1.0) + off;
            let s = self.read(d);
            o[0] += s[0] * w;
            o[1] += s[1] * w;
        }
        *frame = o;
    }

    /// Clear the delay line.
    pub fn reset(&mut self) {
        self.buf.fill([0.0; 2]);
        self.n = 0;
        self.offset = [0.0; 2];
    }
}

// ---------------------------------------------------------------------------
// Interpolation
// ---------------------------------------------------------------------------

/// 4-point, 3rd-order Hermite interpolation.
#[inline]
pub fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
    let c = (x1 - xm1) * 0.5;
    let v = x0 - x1;
    let w = c + v;
    let a = w + v + (x2 - x0) * 0.5;
    let b = w + a;
    (((a * t) - b) * t + c) * t + x0
}

/// Soft limiter: transparent below −1 dBFS, smoothly saturates above.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    const T: f32 = 0.89;
    let a = x.abs();
    if a <= T {
        x
    } else {
        let over = a - T;
        let y = T + (1.0 - T) * (over / (1.0 - T)).tanh();
        y.copysign(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gain of a processor for a sine, measured as RMS ratio over the second
    /// half (sample peaks would under-read high frequencies).
    fn sine_gain<F: FnMut(&mut [f32; 2])>(hz: f32, sr: f32, mut f: F) -> f32 {
        let n = (sr * 0.5) as usize;
        let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
        for i in 0..n {
            let x = (TAU * hz * i as f32 / sr).sin();
            let mut fr = [x, x];
            f(&mut fr);
            if i > n / 2 {
                e_in += (x * x) as f64;
                e_out += (fr[0] * fr[0]) as f64;
            }
        }
        (e_out / e_in).sqrt() as f32
    }

    #[test]
    fn eq_flat_when_all_bands_unity() {
        let sr = 48_000.0;
        for hz in [40.0, 120.0, 250.0, 700.0, 2500.0, 6000.0, 14_000.0] {
            let mut eq = ThreeBandEq::new(sr);
            let g = sine_gain(hz, sr, |f| eq.process(f, [1.0; 3]));
            let db = gain_to_db(g);
            assert!(db.abs() < 0.3, "{hz} Hz: {db} dB");
        }
    }

    #[test]
    fn eq_kills_bands() {
        let sr = 48_000.0;
        let mut eq = ThreeBandEq::new(sr);
        let g = sine_gain(50.0, sr, |f| eq.process(f, [0.0, 1.0, 1.0]));
        assert!(gain_to_db(g) < -30.0, "low kill {}", gain_to_db(g));
        let mut eq = ThreeBandEq::new(sr);
        let g = sine_gain(10_000.0, sr, |f| eq.process(f, [1.0, 1.0, 0.0]));
        assert!(gain_to_db(g) < -30.0, "high kill {}", gain_to_db(g));
        let mut eq = ThreeBandEq::new(sr);
        let g = sine_gain(900.0, sr, |f| eq.process(f, [1.0, 0.0, 1.0]));
        assert!(gain_to_db(g) < -15.0, "mid kill {}", gain_to_db(g));
        // Killing the low band leaves the highs untouched.
        let mut eq = ThreeBandEq::new(sr);
        let g = sine_gain(10_000.0, sr, |f| eq.process(f, [0.0, 1.0, 1.0]));
        assert!(gain_to_db(g).abs() < 0.5);
    }

    #[test]
    fn eq_boost_is_six_db() {
        let sr = 44_100.0;
        let mut eq = ThreeBandEq::new(sr);
        let g = sine_gain(60.0, sr, |f| {
            eq.process(f, [eq_knob_to_gain(1.0), 1.0, 1.0])
        });
        assert!((gain_to_db(g) - 6.0).abs() < 0.6, "{}", gain_to_db(g));
    }

    #[test]
    fn eq_knob_mapping() {
        assert!((eq_knob_to_gain(0.5) - 1.0).abs() < 1e-6);
        assert_eq!(eq_knob_to_gain(0.0), 0.0);
        assert!((gain_to_db(eq_knob_to_gain(1.0)) - 6.0).abs() < 1e-3);
        for v in [0.1, 0.3, 0.5, 0.7, 0.9] {
            assert!((eq_gain_to_knob(eq_knob_to_gain(v)) - v).abs() < 1e-3);
        }
        let mut last = -1.0;
        for i in 0..=100 {
            let g = eq_knob_to_gain(i as f32 / 100.0);
            assert!(g >= last);
            last = g;
        }
    }

    #[test]
    fn trim_mapping() {
        assert!((trim_knob_to_gain(0.5) - 1.0).abs() < 1e-6);
        assert!((gain_to_db(trim_knob_to_gain(1.0)) - 12.0).abs() < 1e-3);
        assert!((trim_gain_to_knob(trim_knob_to_gain(0.3)) - 0.3).abs() < 1e-4);
    }

    #[test]
    fn crossfader_endpoints_for_every_curve() {
        for c in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let (a, b) = crossfader_gains(-1.0, c);
            assert!((a - 1.0).abs() < 1e-6 && b.abs() < 1e-6, "curve {c}");
            let (a, b) = crossfader_gains(1.0, c);
            assert!(a.abs() < 1e-6 && (b - 1.0).abs() < 1e-6, "curve {c}");
        }
    }

    #[test]
    fn crossfader_centre_levels() {
        // Linear: −6 dB each side.
        let (a, b) = crossfader_gains(0.0, 0.0);
        assert!((a - 0.5).abs() < 1e-6 && (b - 0.5).abs() < 1e-6);
        // Constant power: sum of squares is 1 everywhere.
        for i in 0..=20 {
            let p = -1.0 + i as f32 / 10.0;
            let (a, b) = crossfader_gains(p, 0.5);
            assert!((a * a + b * b - 1.0).abs() < 1e-4, "pos {p}");
        }
        // Sharp: both full in the centre.
        let (a, b) = crossfader_gains(0.0, 1.0);
        assert!((a - 1.0).abs() < 1e-6 && (b - 1.0).abs() < 1e-6);
    }

    #[test]
    fn crossfader_is_monotonic() {
        for c in [0.0, 0.3, 0.5, 0.8, 1.0] {
            let mut last = f32::MAX;
            for i in 0..=100 {
                let g = crossfader_side_gain(i as f32 / 100.0, c);
                assert!(g <= last + 1e-6, "curve {c} at {i}");
                last = g;
            }
        }
    }

    #[test]
    fn channel_fader_curve() {
        assert_eq!(channel_fader_gain(0.0), 0.0);
        assert!((channel_fader_gain(1.0) - 1.0).abs() < 1e-6);
        assert!(channel_fader_gain(0.5) < 0.5);
    }

    #[test]
    fn sweep_filter_centre_is_transparent() {
        let sr = 48_000.0;
        for hz in [50.0, 1000.0, 12_000.0] {
            let mut f = SweepFilter::new(sr);
            let g = sine_gain(hz, sr, |fr| f.process(fr, 0.0));
            assert!(gain_to_db(g).abs() < 0.1, "{hz}");
        }
    }

    #[test]
    fn sweep_filter_cuts() {
        let sr = 48_000.0;
        let mut f = SweepFilter::new(sr);
        let g = sine_gain(8000.0, sr, |fr| f.process(fr, -0.8));
        assert!(gain_to_db(g) < -20.0, "lp {}", gain_to_db(g));
        let mut f = SweepFilter::new(sr);
        let g = sine_gain(80.0, sr, |fr| f.process(fr, 0.8));
        assert!(gain_to_db(g) < -20.0, "hp {}", gain_to_db(g));
    }

    fn zero_cross_freq(sig: &[f32], sr: f32) -> f32 {
        let mut n = 0;
        for w in sig.windows(2) {
            if w[0] <= 0.0 && w[1] > 0.0 {
                n += 1;
            }
        }
        n as f32 / (sig.len() as f32 / sr)
    }

    #[test]
    fn pitch_shifter_restores_pitch() {
        let sr = 48_000.0;
        let tempo = 1.1f32;
        // Signal already sped up by the tempo ratio (440 Hz → 484 Hz).
        let mut ps = PitchShifter::new(sr);
        let mut out = Vec::new();
        for i in 0..(sr as usize) {
            let x = (TAU * 440.0 * tempo * i as f32 / sr).sin();
            let mut fr = [x, x];
            ps.process(&mut fr, 1.0 / tempo);
            out.push(fr[0]);
        }
        let f = zero_cross_freq(&out[4800..], sr);
        assert!((f - 440.0).abs() < 8.0, "got {f} Hz");
    }

    #[test]
    fn soft_limiter_bounds() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert!(soft_limit(3.0) <= 1.0);
        assert!(soft_limit(-3.0) >= -1.0);
    }

    #[test]
    fn hermite_hits_samples() {
        assert_eq!(hermite(0.0, 1.0, 2.0, 3.0, 0.0), 1.0);
        assert!((hermite(0.0, 1.0, 2.0, 3.0, 0.5) - 1.5).abs() < 1e-6);
    }
}
