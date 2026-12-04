//! Automix transitions.
//!
//! * [`curves`] – pure functions: volume, EQ and filter of the outgoing and
//!   the incoming deck at a point `t` (0..1) of a transition.
//! * [`AutoPlan`] – one transition. The GUI thread builds it and sends it as
//!   [`crate::Command::AutoPlan`]; the engine evaluates it every block on the
//!   beat position of the incoming deck, so the transition is beat-accurate
//!   and independent of the GUI frame rate.
//!
//! The automation never touches the user's faders and knobs: it writes the
//! extra multipliers `auto_vol`, `auto_eq` and `auto_hpf` of
//! [`crate::params::DeckParams`], which the engine applies on top (through
//! the same smoothers).

/// Kind of transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransitionKind {
    /// Equal-power volume crossfade.
    Crossfade = 0,
    /// Bass swap in the middle, mids and highs blended softly.
    #[default]
    EqSwap = 1,
    /// The outgoing track is faded out with the high-pass filter.
    Filter = 2,
}

impl TransitionKind {
    /// All kinds in display order.
    pub const ALL: [TransitionKind; 3] = [Self::Crossfade, Self::EqSwap, Self::Filter];

    /// Decode from the stored integer.
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Crossfade,
            2 => Self::Filter,
            _ => Self::EqSwap,
        }
    }
}

/// Automation values of both decks at one moment of a transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixState {
    /// Volume multiplier of the outgoing deck.
    pub out_vol: f32,
    /// Volume multiplier of the incoming deck.
    pub in_vol: f32,
    /// Low band of the outgoing deck (1 = as set, 0 = killed).
    pub out_low: f32,
    /// Low band of the incoming deck.
    pub in_low: f32,
    /// Mid and high bands of the outgoing deck.
    pub out_high: f32,
    /// Mid and high bands of the incoming deck.
    pub in_high: f32,
    /// High-pass amount added to the outgoing deck's filter (0..1).
    pub out_hpf: f32,
}

impl MixState {
    /// Nothing changed (end state for the incoming deck, start state for
    /// the outgoing one).
    pub const NEUTRAL: MixState = MixState {
        out_vol: 1.0,
        in_vol: 1.0,
        out_low: 1.0,
        in_low: 1.0,
        out_high: 1.0,
        in_high: 1.0,
        out_hpf: 0.0,
    };
}

/// Linear 0→1 between `a` and `b`.
fn ramp(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

/// Smooth S-curve 0→1.
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Width of the bass swap as a share of the transition.
pub const BASS_SWAP: f32 = 1.0 / 16.0;

/// Automation at `t` (0 = start, 1 = end of the transition).
pub fn curves(kind: TransitionKind, t: f32) -> MixState {
    let t = t.clamp(0.0, 1.0);
    match kind {
        TransitionKind::Crossfade => {
            let a = t * std::f32::consts::FRAC_PI_2;
            MixState {
                out_vol: a.cos(),
                in_vol: a.sin(),
                ..MixState::NEUTRAL
            }
        }
        TransitionKind::EqSwap => MixState {
            // The incoming fader comes up in the first quarter (without its
            // bass), the outgoing one goes down in the last quarter.
            in_vol: smooth(ramp(t, 0.0, 0.25)),
            out_vol: 1.0 - smooth(ramp(t, 0.75, 1.0)),
            // Mids and highs: soft blend over each half.
            in_high: smooth(ramp(t, 0.0, 0.5)),
            out_high: 1.0 - smooth(ramp(t, 0.5, 1.0)),
            // Bass swap in the middle: the old bass is fully out before the
            // new one starts to come in.
            out_low: 1.0 - ramp(t, 0.5 - BASS_SWAP, 0.5),
            in_low: ramp(t, 0.5, 0.5 + BASS_SWAP),
            out_hpf: 0.0,
        },
        TransitionKind::Filter => MixState {
            out_hpf: 0.85 * smooth(ramp(t, 0.0, 0.9)),
            out_vol: 1.0 - smooth(ramp(t, 0.7, 1.0)),
            in_vol: smooth(ramp(t, 0.0, 0.4)),
            in_low: smooth(ramp(t, 0.25, 0.5)),
            ..MixState::NEUTRAL
        },
    }
}

/// One Automix transition, run by the engine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoPlan {
    /// Id chosen by the GUI (published in the status while it runs).
    pub id: u32,
    /// Deck that is playing now.
    pub outgoing: usize,
    /// Deck that takes over.
    pub incoming: usize,
    /// Beat index of the incoming deck where the transition starts (its
    /// mix-in; 0 = first downbeat of its grid).
    pub start_beat: f64,
    /// Length of the transition in beats (of the incoming deck).
    pub beats: f64,
    /// Kind of transition.
    pub kind: TransitionKind,
    /// The incoming deck follows the tempo of the outgoing one during the
    /// transition (SYNC); switched off at the end.
    pub sync: bool,
    /// Beats after the transition in which the incoming deck returns to
    /// its original tempo (0 = keep the tempo).
    pub tempo_return_beats: f64,
    /// FX unit for an echo-out on the outgoing deck (last quarter).
    pub echo_unit: Option<usize>,
}

/// Phase of the running plan (published in [`crate::params::AutomixStatus`]).
pub mod phase {
    /// No plan.
    pub const IDLE: u32 = 0;
    /// Waiting for the incoming deck to start.
    pub const WAITING: u32 = 1;
    /// Transition running.
    pub const TRANSITION: u32 = 2;
    /// Tempo of the new track returns to its original value.
    pub const TEMPO_RETURN: u32 = 3;
    /// Finished.
    pub const DONE: u32 = 4;
}

/// Pitch fader position during the tempo return: from `from` (end of the
/// transition) linearly to 0 after `beats` beats.
pub fn tempo_return_pitch(from: f32, beats_done: f64, beats: f64) -> f32 {
    if beats <= 0.0 {
        return 0.0;
    }
    let f = (beats_done / beats).clamp(0.0, 1.0) as f32;
    from * (1.0 - f)
}

/// Fader position that gives `gain` (inverse of
/// [`crate::dsp::channel_fader_gain`]).
pub fn fader_for_gain(gain: f32) -> f32 {
    gain.clamp(0.0, 1.0).powf(0.4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_swap_never_has_both_basses_fully_open() {
        for i in 0..=10_000 {
            let t = i as f32 / 10_000.0;
            let m = curves(TransitionKind::EqSwap, t);
            assert!(
                !(m.out_low > 0.999 && m.in_low > 0.999),
                "both basses open at t={t}"
            );
            assert!(m.out_low + m.in_low <= 1.0 + 1e-6, "bass sum at t={t}");
        }
        let start = curves(TransitionKind::EqSwap, 0.0);
        assert_eq!(
            (start.out_vol, start.out_low, start.in_vol),
            (1.0, 1.0, 0.0)
        );
        let end = curves(TransitionKind::EqSwap, 1.0);
        assert_eq!(
            (end.out_vol, end.in_vol, end.in_low, end.in_high),
            (0.0, 1.0, 1.0, 1.0)
        );
    }

    #[test]
    fn every_kind_starts_with_the_old_and_ends_with_the_new_track() {
        for k in TransitionKind::ALL {
            let a = curves(k, 0.0);
            let b = curves(k, 1.0);
            assert!(a.out_vol > 0.999 && a.in_vol < 0.001, "{k:?} start");
            assert!(b.out_vol < 0.001 && b.in_vol > 0.999, "{k:?} end");
            assert!(
                b.in_low > 0.999 && b.in_high > 0.999,
                "{k:?} new track fully in"
            );
            // Equal power for the crossfade.
            let m = curves(TransitionKind::Crossfade, 0.5);
            assert!((m.out_vol.powi(2) + m.in_vol.powi(2) - 1.0).abs() < 1e-5);
        }
        assert!(curves(TransitionKind::Filter, 0.9).out_hpf > 0.8);
    }

    #[test]
    fn helpers() {
        assert_eq!(tempo_return_pitch(-0.5, 16.0, 16.0), 0.0);
        assert_eq!(tempo_return_pitch(-0.5, 0.0, 16.0), -0.5);
        assert_eq!(tempo_return_pitch(-0.5, 8.0, 16.0), -0.25);
        for g in [0.0f32, 0.1, 0.5, 1.0] {
            let f = fader_for_gain(g);
            assert!((crate::dsp::channel_fader_gain(f) - g).abs() < 1e-5);
        }
        assert_eq!(TransitionKind::from_u32(2), TransitionKind::Filter);
    }
}
