//! Translation table: Mixxx group and control names ↔ CrateDeck targets and
//! LED states. Pure data and lookups; every row is tested, also in the
//! reverse direction (used by the export).
//!
//! Value ranges: Mixxx's `rate` (−1..1), `volume` (0..1), EQ (0..4, neutral
//! 1, as a knob 0..1 with the centre at 0.5), `super1` (0..1, centre 0.5)
//! and `headMix` (−1..1) all come from the hardware as 0..1 and are
//! scaled by the CrateDeck target itself (`pitch`: value·2−1, EQ and filter
//! as knobs, `mixer.cue_mix` 0..1), so no extra scaling is applied here.

/// What kind of control a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Button.
    Button,
    /// Fader or knob.
    Absolute,
    /// Encoder.
    Relative,
}

/// A translated control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tr {
    /// CrateDeck target.
    pub target: String,
    /// Kind.
    pub kind: Kind,
}

/// A translated LED state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutTr {
    /// CrateDeck LED state.
    pub state: String,
    /// A level (`Value`), not on/off.
    pub level: bool,
}

/// `[Channel3]` → 3.
fn channel_no(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[Channel")?
        .strip_suffix(']')?
        .parse()
        .ok()?;
    (1..=4).contains(&n).then_some(n)
}

/// `[EqualizerRack1_[Channel2]_Effect1]` → 2.
fn eq_channel(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[EqualizerRack1_[Channel")?
        .strip_suffix("]_Effect1]")?
        .parse()
        .ok()?;
    (1..=4).contains(&n).then_some(n)
}

/// `[QuickEffectRack1_[Channel2]]` → 2.
fn quick_channel(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[QuickEffectRack1_[Channel")?
        .strip_suffix("]]")?
        .parse()
        .ok()?;
    (1..=4).contains(&n).then_some(n)
}

/// `[Sampler5]` → 5.
fn sampler_no(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[Sampler")?
        .strip_suffix(']')?
        .parse()
        .ok()?;
    (1..=16).contains(&n).then_some(n)
}

/// `[EffectRack1_EffectUnit2]` → 2.
fn unit_no(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[EffectRack1_EffectUnit")?
        .strip_suffix(']')?
        .parse()
        .ok()?;
    (1..=2).contains(&n).then_some(n)
}

/// `[EffectRack1_EffectUnit2_Effect1]` → 2.
fn unit_effect1_no(group: &str) -> Option<usize> {
    let n: usize = group
        .strip_prefix("[EffectRack1_EffectUnit")?
        .strip_suffix("_Effect1]")?
        .parse()
        .ok()?;
    (1..=2).contains(&n).then_some(n)
}

/// Controls of `[ChannelN]`: Mixxx name, CrateDeck suffix, kind.
pub const CHANNEL_CONTROLS: &[(&str, &str, Kind)] = &[
    ("play", "play", Kind::Button),
    ("cue_default", "cue", Kind::Button),
    ("sync_enabled", "sync", Kind::Button),
    ("sync_leader", "sync_master", Kind::Button),
    ("pfl", "pfl", Kind::Button),
    ("keylock", "keylock", Kind::Button),
    ("slip_enabled", "slip", Kind::Button),
    ("reverse", "reverse", Kind::Button),
    ("start", "to_start", Kind::Button),
    ("play_stutter", "stutter", Kind::Button),
    ("LoadSelectedTrack", "load", Kind::Button),
    ("loop_in", "loop_in", Kind::Button),
    ("loop_out", "loop_out", Kind::Button),
    ("reloop_toggle", "reloop", Kind::Button),
    ("loop_halve", "loop_halve", Kind::Button),
    ("loop_double", "loop_double", Kind::Button),
    ("beatjump_forward", "jump_fwd", Kind::Button),
    ("beatjump_backward", "jump_back", Kind::Button),
    ("rate_temp_up", "bend_up", Kind::Button),
    ("rate_temp_down", "bend_down", Kind::Button),
    ("brake_activate", "brake", Kind::Button),
    ("volume", "volume", Kind::Absolute),
    ("pregain", "gain", Kind::Absolute),
    ("rate", "pitch", Kind::Absolute),
    ("jog", "jog_bend", Kind::Relative),
    ("reloop_exit", "reloop", Kind::Button),
    ("beatsync", "sync", Kind::Button),
    ("reverseroll", "censor", Kind::Button),
    ("beatloop_activate", "autoloop", Kind::Button),
    ("start_stop", "to_start", Kind::Button),
];

/// Mixxx values a script may only *read* (CrateDeck has the state, but no
/// control to set it): group `[ChannelN]` unless noted.
pub const CHANNEL_READS: &[&str] = &[
    "play",
    "play_indicator",
    "cue_indicator",
    "duration",
    "rate",
    "rateRange",
    "vu_meter",
    "VuMeter",
    "VuMeterL",
    "VuMeterR",
    "quantize",
    "loop_enabled",
    "loop_start_position",
    "loop_end_position",
    "track_loaded",
    "pfl",
    "keylock",
    "slip_enabled",
    "sync_enabled",
    "sync_leader",
    "volume",
    "pregain",
    "playposition",
    "beat_active",
    "bpm",
    "file_bpm",
];

/// Is `group key` something CrateDeck can tell a script (value reads)?
pub fn readable(group: &str, key: &str) -> bool {
    if channel_no(group).is_some() {
        if CHANNEL_READS.contains(&key) || loop_size(key, "beatloop_", "_enabled").is_some() {
            return true;
        }
        return key
            .strip_prefix("hotcue_")
            .and_then(|r| r.split('_').next())
            .and_then(|k| k.parse::<usize>().ok())
            .is_some_and(|k| (1..=8).contains(&k))
            && (key.ends_with("_enabled")
                || key.ends_with("_status")
                || key.ends_with("_position"));
    }
    // Effect units: whether a slot is on, whether a deck is assigned.
    if unit_no(group).is_some() && (key == "enabled" || group_enable_channel(key).is_some()) {
        return true;
    }
    if unit_effect_no(group).is_some() && key == "enabled" {
        return true;
    }
    if sampler_no(group).is_some() {
        return matches!(key, "play" | "play_indicator" | "track_loaded");
    }
    matches!(
        (group, key),
        ("[App]", "num_samplers")
            | ("[Master]", "crossfader")
            | ("[Master]", "headMix")
            | ("[Master]", "headGain")
            | ("[Master]", "gain")
            | ("[Master]", "VuMeterL")
            | ("[Master]", "VuMeterR")
            | ("[Master]", "samplerate")
    )
}

/// LED states of `[ChannelN]` (decks 1 and 2): Mixxx name, state, level.
pub const CHANNEL_OUTPUTS: &[(&str, &str, bool)] = &[
    ("play_indicator", "play", false),
    ("play", "play", false),
    ("cue_indicator", "cue", false),
    ("sync_enabled", "sync", false),
    ("pfl", "pfl", false),
    ("loop_enabled", "loop_active", false),
    ("slip_enabled", "slip", false),
    ("keylock", "keylock", false),
    ("VuMeter", "vu", true),
];

/// Loop sizes with Mixxx's names (`beatloop_0.5_toggle`): the `BeatLoop`
/// actions of CrateDeck.
pub const LOOP_NAMES: [&str; 12] = [
    "0.03125", "0.0625", "0.125", "0.25", "0.5", "1", "2", "4", "8", "16", "32", "64",
];

/// Loop rolls: Mixxx size → the `Roll` action of CrateDeck.
pub const ROLL_NAMES: [(&str, &str); 5] = [
    ("0.0625", "roll_1_16"),
    ("0.125", "roll_1_8"),
    ("0.25", "roll_1_4"),
    ("0.5", "roll_1_2"),
    ("1", "roll_1"),
];

/// Effect slots of a Mixxx effect unit: CrateDeck has one effect per unit.
/// Slot 1 is Echo, slot 2 Reverb, slot 3 Flanger; "enabled" of a slot
/// switches the unit to that effect and on, or off again.
pub const EFFECT_SLOTS: [&str; 3] = ["Echo", "Reverb", "Flanger"];

/// `[EffectRack1_EffectUnit2_Effect3]` → (2, 3).
fn unit_effect_no(group: &str) -> Option<(usize, usize)> {
    let r = group
        .strip_prefix("[EffectRack1_EffectUnit")?
        .strip_suffix(']')?;
    let (u, k) = r.split_once("_Effect")?;
    let (u, k): (usize, usize) = (u.parse().ok()?, k.parse().ok()?);
    ((1..=2).contains(&u) && (1..=3).contains(&k)).then_some((u, k))
}

/// `group_[Channel3]_enable` → 3.
fn group_enable_channel(key: &str) -> Option<usize> {
    let n: usize = key
        .strip_prefix("group_[Channel")?
        .strip_suffix("]_enable")?
        .parse()
        .ok()?;
    (1..=4).contains(&n).then_some(n)
}

/// `beatloop_0.5_toggle` → "0.5" (`suffix` = "toggle", "activate", "enabled").
fn loop_size<'a>(key: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    let s = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
    LOOP_NAMES.contains(&s).then_some(s)
}

/// Translate a control (`None` = CrateDeck has no counterpart).
pub fn control(group: &str, key: &str) -> Option<Tr> {
    let tr = |target: String, kind| Some(Tr { target, kind });
    if let Some(n) = channel_no(group) {
        if let Some(k) = key
            .strip_prefix("hotcue_")
            .and_then(|r| r.strip_suffix("_clear"))
            .and_then(|k| k.parse::<usize>().ok())
            .filter(|k| (1..=8).contains(k))
        {
            return tr(format!("deck{n}.hotcue{k}_clear"), Kind::Button);
        }
        if let Some(s) = loop_size(key, "beatloop_", "_toggle")
            .or_else(|| loop_size(key, "beatloop_", "_activate"))
        {
            return tr(format!("deck{n}.beatloop_{s}"), Kind::Button);
        }
        if let Some((_, roll)) = key
            .strip_prefix("beatlooproll_")
            .and_then(|r| r.strip_suffix("_activate"))
            .and_then(|s| ROLL_NAMES.iter().find(|(n, _)| *n == s))
        {
            return tr(format!("deck{n}.{roll}"), Kind::Button);
        }
        if let Some(k) = key
            .strip_prefix("hotcue_")
            .and_then(|r| r.strip_suffix("_activate"))
            .and_then(|k| k.parse::<usize>().ok())
            .filter(|k| (1..=8).contains(k))
        {
            return tr(format!("deck{n}.hotcue{k}"), Kind::Button);
        }
        return CHANNEL_CONTROLS
            .iter()
            .find(|(m, _, _)| *m == key)
            .and_then(|(_, s, kind)| tr(format!("deck{n}.{s}"), *kind));
    }
    if let Some(n) = eq_channel(group) {
        let band = match key {
            "parameter1" => "eq_low",
            "parameter2" => "eq_mid",
            "parameter3" => "eq_high",
            _ => return None,
        };
        return tr(format!("deck{n}.{band}"), Kind::Absolute);
    }
    if let Some(n) = quick_channel(group) {
        return (key == "super1").then(|| Tr {
            target: format!("deck{n}.filter"),
            kind: Kind::Absolute,
        });
    }
    if let Some(n) = sampler_no(group) {
        return matches!(key, "cue_gotoandplay" | "start_play" | "play").then(|| Tr {
            target: format!("sampler.slot{n}"),
            kind: Kind::Button,
        });
    }
    if let Some(n) = unit_no(group) {
        if let Some(m) = group_enable_channel(key) {
            return tr(format!("fx{n}.assign_deck{m}"), Kind::Button);
        }
        return match key {
            "mix" | "super1" => tr(format!("fx{n}.wet"), Kind::Absolute),
            "enabled" => tr(format!("fx{n}.on"), Kind::Button),
            _ => None,
        };
    }
    if let Some((n, k)) = unit_effect_no(group) {
        return match key {
            "enabled" => tr(format!("fx{n}.effect{k}"), Kind::Button),
            "effect_selector" => tr(format!("fx{n}.next_effect"), Kind::Button),
            "meta" => tr(format!("fx{n}.param"), Kind::Absolute),
            _ => None,
        };
    }
    if let Some(n) = unit_effect1_no(group) {
        return (key == "meta").then(|| Tr {
            target: format!("fx{n}.param"),
            kind: Kind::Absolute,
        });
    }
    match (group, key) {
        ("[Master]", "crossfader") => tr("mixer.crossfader".into(), Kind::Absolute),
        ("[Master]", "headMix") => tr("mixer.cue_mix".into(), Kind::Absolute),
        ("[Master]", "headGain") => tr("mixer.cue_volume".into(), Kind::Absolute),
        ("[Master]", "gain") => tr("mixer.master".into(), Kind::Absolute),
        ("[Library]", "MoveVertical") | ("[Playlist]", "SelectTrackKnob") => {
            tr("library.browse".into(), Kind::Relative)
        }
        ("[Playlist]", "SelectPrevPlaylist") => tr("library.sidebar_prev".into(), Kind::Button),
        ("[Playlist]", "SelectNextPlaylist") => tr("library.sidebar_next".into(), Kind::Button),
        ("[Library]", "MoveUp") | ("[Playlist]", "SelectPrevTrack") => {
            tr("library.up".into(), Kind::Button)
        }
        ("[Library]", "MoveDown") | ("[Playlist]", "SelectNextTrack") => {
            tr("library.down".into(), Kind::Button)
        }
        _ => None,
    }
}

/// Translate an LED output.
pub fn output(group: &str, key: &str) -> Option<OutTr> {
    if let Some(n) = channel_no(group).filter(|n| *n <= 2) {
        if let Some(k) = key
            .strip_prefix("hotcue_")
            .and_then(|r| {
                r.strip_suffix("_enabled")
                    .or_else(|| r.strip_suffix("_status"))
            })
            .and_then(|k| k.parse::<usize>().ok())
            .filter(|k| (1..=8).contains(k))
        {
            return Some(OutTr {
                state: format!("side{n}.hotcue_{k}"),
                level: false,
            });
        }
        return CHANNEL_OUTPUTS
            .iter()
            .find(|(m, _, _)| *m == key)
            .map(|(_, s, level)| OutTr {
                state: format!("side{n}.{s}"),
                level: *level,
            });
    }
    if let Some(n) = sampler_no(group) {
        return (key == "play_indicator" || key == "play").then(|| OutTr {
            state: format!("sampler_{n}"),
            level: false,
        });
    }
    None
}

/// The Mixxx group and control of a CrateDeck target (for the export).
pub fn reverse_control(target: &str) -> Option<(String, &'static str)> {
    // Leak-free: names come from the static tables.
    let (head, rest) = target.split_once('.')?;
    let side_deck = |h: &str| -> Option<usize> {
        match h {
            "side1" => Some(1),
            "side2" => Some(2),
            _ => h
                .strip_prefix("deck")
                .and_then(|n| n.parse().ok())
                .filter(|n| (1..=4).contains(n)),
        }
    };
    if let Some(n) = side_deck(head) {
        let g = format!("[Channel{n}]");
        if let Some(k) = rest
            .strip_prefix("hotcue")
            .and_then(|k| k.parse::<usize>().ok())
        {
            const KEYS: [&str; 8] = [
                "hotcue_1_activate",
                "hotcue_2_activate",
                "hotcue_3_activate",
                "hotcue_4_activate",
                "hotcue_5_activate",
                "hotcue_6_activate",
                "hotcue_7_activate",
                "hotcue_8_activate",
            ];
            return (1..=8).contains(&k).then(|| (g, KEYS[k - 1]));
        }
        if let Some(k) = rest
            .strip_prefix("hotcue")
            .and_then(|r| r.strip_suffix("_clear"))
            .and_then(|k| k.parse::<usize>().ok())
            .filter(|k| (1..=8).contains(k))
        {
            const KEYS: [&str; 8] = [
                "hotcue_1_clear",
                "hotcue_2_clear",
                "hotcue_3_clear",
                "hotcue_4_clear",
                "hotcue_5_clear",
                "hotcue_6_clear",
                "hotcue_7_clear",
                "hotcue_8_clear",
            ];
            return Some((g, KEYS[k - 1]));
        }
        if let Some(s) = rest.strip_prefix("beatloop_") {
            return LOOP_KEYS_TOGGLE
                .iter()
                .find(|(n, _)| *n == s)
                .map(|(_, k)| (g, *k));
        }
        if let Some((n, _)) = ROLL_NAMES.iter().find(|(_, r)| *r == rest) {
            return ROLL_KEYS.iter().find(|(s, _)| s == n).map(|(_, k)| (g, *k));
        }
        if let Some((m, _, _)) = CHANNEL_CONTROLS.iter().find(|(_, s, _)| *s == rest) {
            return Some((g, m));
        }
        let (grp, key) = match rest {
            "eq_low" => (
                format!("[EqualizerRack1_[Channel{n}]_Effect1]"),
                "parameter1",
            ),
            "eq_mid" => (
                format!("[EqualizerRack1_[Channel{n}]_Effect1]"),
                "parameter2",
            ),
            "eq_high" => (
                format!("[EqualizerRack1_[Channel{n}]_Effect1]"),
                "parameter3",
            ),
            "filter" => (format!("[QuickEffectRack1_[Channel{n}]]"), "super1"),
            _ => return None,
        };
        return Some((grp, key));
    }
    if let Some((u, what)) = target
        .strip_prefix("fx")
        .and_then(|r| r.split_once('.'))
        .and_then(|(u, w)| Some((u.parse::<usize>().ok().filter(|u| (1..=2).contains(u))?, w)))
    {
        const ASSIGN_KEYS: [&str; 4] = [
            "group_[Channel1]_enable",
            "group_[Channel2]_enable",
            "group_[Channel3]_enable",
            "group_[Channel4]_enable",
        ];
        if let Some(m) = what
            .strip_prefix("assign_deck")
            .and_then(|m| m.parse::<usize>().ok())
            .filter(|m| (1..=4).contains(m))
        {
            return Some((format!("[EffectRack1_EffectUnit{u}]"), ASSIGN_KEYS[m - 1]));
        }
        if let Some(k) = what
            .strip_prefix("effect")
            .and_then(|k| k.parse::<usize>().ok())
            .filter(|k| (1..=3).contains(k))
        {
            return Some((format!("[EffectRack1_EffectUnit{u}_Effect{k}]"), "enabled"));
        }
        if what == "next_effect" {
            return Some((
                format!("[EffectRack1_EffectUnit{u}_Effect1]"),
                "effect_selector",
            ));
        }
    }
    match target {
        "mixer.crossfader" => Some(("[Master]".into(), "crossfader")),
        "mixer.cue_mix" => Some(("[Master]".into(), "headMix")),
        "mixer.cue_volume" => Some(("[Master]".into(), "headGain")),
        "mixer.master" => Some(("[Master]".into(), "gain")),
        "library.browse" => Some(("[Library]".into(), "MoveVertical")),
        "library.up" => Some(("[Library]".into(), "MoveUp")),
        "library.down" => Some(("[Library]".into(), "MoveDown")),
        "fx1.wet" => Some(("[EffectRack1_EffectUnit1]".into(), "mix")),
        "fx2.wet" => Some(("[EffectRack1_EffectUnit2]".into(), "mix")),
        "fx1.on" => Some(("[EffectRack1_EffectUnit1]".into(), "enabled")),
        "fx2.on" => Some(("[EffectRack1_EffectUnit2]".into(), "enabled")),
        "library.sidebar_prev" => Some(("[Playlist]".into(), "SelectPrevPlaylist")),
        "library.sidebar_next" => Some(("[Playlist]".into(), "SelectNextPlaylist")),
        "fx1.param" => Some(("[EffectRack1_EffectUnit1_Effect1]".into(), "meta")),
        "fx2.param" => Some(("[EffectRack1_EffectUnit2_Effect1]".into(), "meta")),
        _ => None,
    }
}

/// `'static` names of the toggle keys (the reverse direction hands out
/// `&'static str`).
const LOOP_KEYS_TOGGLE: [(&str, &str); 12] = [
    ("0.03125", "beatloop_0.03125_toggle"),
    ("0.0625", "beatloop_0.0625_toggle"),
    ("0.125", "beatloop_0.125_toggle"),
    ("0.25", "beatloop_0.25_toggle"),
    ("0.5", "beatloop_0.5_toggle"),
    ("1", "beatloop_1_toggle"),
    ("2", "beatloop_2_toggle"),
    ("4", "beatloop_4_toggle"),
    ("8", "beatloop_8_toggle"),
    ("16", "beatloop_16_toggle"),
    ("32", "beatloop_32_toggle"),
    ("64", "beatloop_64_toggle"),
];

const ROLL_KEYS: [(&str, &str); 5] = [
    ("0.0625", "beatlooproll_0.0625_activate"),
    ("0.125", "beatlooproll_0.125_activate"),
    ("0.25", "beatlooproll_0.25_activate"),
    ("0.5", "beatlooproll_0.5_activate"),
    ("1", "beatlooproll_1_activate"),
];

/// The Mixxx group and control of a CrateDeck LED state.
pub fn reverse_output(state: &str) -> Option<(String, &'static str)> {
    let (head, rest) = state.split_once('.')?;
    let n = match head {
        "side1" => 1,
        "side2" => 2,
        _ => return None,
    };
    if let Some(k) = rest
        .strip_prefix("hotcue_")
        .and_then(|k| k.parse::<usize>().ok())
    {
        const KEYS: [&str; 8] = [
            "hotcue_1_enabled",
            "hotcue_2_enabled",
            "hotcue_3_enabled",
            "hotcue_4_enabled",
            "hotcue_5_enabled",
            "hotcue_6_enabled",
            "hotcue_7_enabled",
            "hotcue_8_enabled",
        ];
        return (1..=8)
            .contains(&k)
            .then(|| (format!("[Channel{n}]"), KEYS[k - 1]));
    }
    CHANNEL_OUTPUTS
        .iter()
        .find(|(_, s, _)| *s == rest)
        .map(|(m, _, _)| (format!("[Channel{n}]"), *m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_channel_control_translates_and_comes_back() {
        for n in 1..=4 {
            let group = format!("[Channel{n}]");
            for (m, s, kind) in CHANNEL_CONTROLS {
                let t = control(&group, m).unwrap_or_else(|| panic!("{m}"));
                assert_eq!(t.target, format!("deck{n}.{s}"));
                assert_eq!(t.kind, *kind, "{m}");
                let (g, k) = reverse_control(&t.target).unwrap_or_else(|| panic!("{s}"));
                // Several Mixxx names may share a target; the first wins.
                assert_eq!(g, group);
                assert_eq!(control(&g, k).unwrap().target, t.target, "{m}");
            }
            for k in 1..=8 {
                let t = control(&group, &format!("hotcue_{k}_activate")).unwrap();
                assert_eq!(t.target, format!("deck{n}.hotcue{k}"));
                let (g, key) = reverse_control(&t.target).unwrap();
                assert_eq!(
                    (g.as_str(), key.to_string()),
                    (group.as_str(), format!("hotcue_{k}_activate"))
                );
            }
            assert!(control(&group, "hotcue_9_activate").is_none());
        }
        assert!(control("[Channel5]", "play").is_none());
    }

    #[test]
    fn eq_filter_master_sampler_effects_library() {
        let c = |g: &str, k: &str| control(g, k).map(|t| (t.target, t.kind));
        assert_eq!(
            c("[EqualizerRack1_[Channel1]_Effect1]", "parameter1"),
            Some(("deck1.eq_low".into(), Kind::Absolute))
        );
        assert_eq!(
            c("[EqualizerRack1_[Channel2]_Effect1]", "parameter2")
                .unwrap()
                .0,
            "deck2.eq_mid"
        );
        assert_eq!(
            c("[EqualizerRack1_[Channel3]_Effect1]", "parameter3")
                .unwrap()
                .0,
            "deck3.eq_high"
        );
        assert_eq!(c("[EqualizerRack1_[Channel1]_Effect1]", "parameter4"), None);
        assert_eq!(
            c("[QuickEffectRack1_[Channel4]]", "super1").unwrap().0,
            "deck4.filter"
        );
        assert_eq!(c("[Master]", "crossfader").unwrap().0, "mixer.crossfader");
        assert_eq!(c("[Master]", "headMix").unwrap().0, "mixer.cue_mix");
        assert_eq!(c("[Master]", "headGain").unwrap().0, "mixer.cue_volume");
        assert_eq!(c("[Master]", "gain").unwrap().0, "mixer.master");
        assert_eq!(
            c("[Sampler3]", "cue_gotoandplay").unwrap().0,
            "sampler.slot3"
        );
        assert_eq!(c("[Sampler17]", "play"), None);
        assert_eq!(c("[EffectRack1_EffectUnit2]", "mix").unwrap().0, "fx2.wet");
        assert_eq!(c("[EffectRack1_EffectUnit3]", "mix"), None);
        assert_eq!(
            c("[Library]", "MoveVertical"),
            Some(("library.browse".into(), Kind::Relative))
        );
        assert_eq!(c("[Library]", "focused_widget"), None);
        assert_eq!(c("[Master]", "unknown_thing"), None);
        // And back.
        for t in [
            "mixer.crossfader",
            "mixer.cue_mix",
            "mixer.cue_volume",
            "mixer.master",
            "library.browse",
            "fx1.wet",
            "fx2.param",
            "deck2.eq_high",
            "side1.filter",
        ] {
            let (g, k) = reverse_control(t).unwrap_or_else(|| panic!("{t}"));
            let back = control(&g, k).unwrap().target;
            assert_eq!(
                back.replace("deck1.", "side1.").replace("deck2.", "side2."),
                t.replace("deck1.", "side1.").replace("deck2.", "side2.")
            );
        }
    }

    #[test]
    fn hot_cue_clear_loops_rolls_effects_and_sidebar_translate_both_ways() {
        let c = |g: &str, k: &str| control(g, k).map(|t| (t.target, t.kind));
        for n in 1..=4 {
            let g = format!("[Channel{n}]");
            for k in 1..=8 {
                assert_eq!(
                    c(&g, &format!("hotcue_{k}_clear")),
                    Some((format!("deck{n}.hotcue{k}_clear"), Kind::Button))
                );
            }
            for s in LOOP_NAMES {
                for suffix in ["toggle", "activate"] {
                    assert_eq!(
                        c(&g, &format!("beatloop_{s}_{suffix}")).map(|x| x.0),
                        Some(format!("deck{n}.beatloop_{s}")),
                        "{s} {suffix}"
                    );
                }
                assert!(readable(&g, &format!("beatloop_{s}_enabled")), "{s}");
                // Back: the target gives the toggle key.
                let (rg, rk) = reverse_control(&format!("deck{n}.beatloop_{s}")).unwrap();
                assert_eq!(
                    (rg.as_str(), rk),
                    (g.as_str(), format!("beatloop_{s}_toggle").as_str())
                );
            }
            for (s, roll) in ROLL_NAMES {
                assert_eq!(
                    c(&g, &format!("beatlooproll_{s}_activate")).map(|x| x.0),
                    Some(format!("deck{n}.{roll}"))
                );
                let (_, rk) = reverse_control(&format!("deck{n}.{roll}")).unwrap();
                assert_eq!(rk, format!("beatlooproll_{s}_activate"));
            }
            assert_eq!(c(&g, "beatloop_3_toggle"), None, "no such size");
            assert!(readable(&g, "beat_active"));
        }
        for u in 1..=2 {
            let ug = format!("[EffectRack1_EffectUnit{u}]");
            for m in 1..=4 {
                let key = format!("group_[Channel{m}]_enable");
                assert_eq!(
                    c(&ug, &key),
                    Some((format!("fx{u}.assign_deck{m}"), Kind::Button))
                );
                assert!(readable(&ug, &key));
                let (rg, rk) = reverse_control(&format!("fx{u}.assign_deck{m}")).unwrap();
                assert_eq!((rg, rk.to_string()), (ug.clone(), key));
            }
            for k in 1..=3 {
                let eg = format!("[EffectRack1_EffectUnit{u}_Effect{k}]");
                assert_eq!(
                    c(&eg, "enabled"),
                    Some((format!("fx{u}.effect{k}"), Kind::Button))
                );
                assert!(readable(&eg, "enabled"));
                let (rg, rk) = reverse_control(&format!("fx{u}.effect{k}")).unwrap();
                assert_eq!((rg, rk), (eg.clone(), "enabled"));
                assert_eq!(
                    c(&eg, "effect_selector").map(|x| x.0),
                    Some(format!("fx{u}.next_effect"))
                );
            }
            assert_eq!(c(&ug, "mix").map(|x| x.0), Some(format!("fx{u}.wet")));
            assert_eq!(c(&ug, "super1").map(|x| x.0), Some(format!("fx{u}.wet")));
            let (rg, rk) = reverse_control(&format!("fx{u}.next_effect")).unwrap();
            assert_eq!(
                control(&rg, rk).map(|x| x.target),
                Some(format!("fx{u}.next_effect"))
            );
        }
        assert_eq!(c("[EffectRack1_EffectUnit3]", "mix"), None);
        assert_eq!(
            c("[Playlist]", "SelectPrevPlaylist").map(|x| x.0),
            Some("library.sidebar_prev".into())
        );
        assert_eq!(
            c("[Playlist]", "SelectNextPlaylist").map(|x| x.0),
            Some("library.sidebar_next".into())
        );
        for t in ["library.sidebar_prev", "library.sidebar_next"] {
            let (g, k) = reverse_control(t).unwrap();
            assert_eq!(control(&g, k).map(|x| x.target), Some(t.to_string()));
        }
        assert!(
            readable("[Channel1]", "loop_start_position")
                && readable("[Channel2]", "loop_end_position")
        );
    }

    #[test]
    fn leds_translate_for_the_first_two_decks_and_back() {
        for (m, s, level) in CHANNEL_OUTPUTS {
            let o = output("[Channel2]", m).unwrap();
            assert_eq!(
                (o.state.as_str(), o.level),
                (format!("side2.{s}").as_str(), *level)
            );
            let (g, k) = reverse_output(&o.state).unwrap();
            assert_eq!(g, "[Channel2]");
            assert_eq!(output(&g, k).unwrap().state, o.state);
        }
        assert_eq!(
            output("[Channel1]", "hotcue_3_enabled").unwrap().state,
            "side1.hotcue_3"
        );
        assert_eq!(
            output("[Channel1]", "hotcue_3_status").unwrap().state,
            "side1.hotcue_3"
        );
        assert_eq!(
            output("[Channel3]", "play_indicator"),
            None,
            "only sides 1 and 2 have LED states"
        );
        assert_eq!(
            output("[Sampler5]", "play_indicator").unwrap().state,
            "sampler_5"
        );
        assert_eq!(output("[Channel1]", "nonsense"), None);
    }

    #[test]
    fn value_ranges_stay_with_the_target() {
        // rate −1..1, volume 0..1, EQ 0..4, super1 0..1, headMix −1..1 all
        // arrive as hardware 0..1; the targets scale (see the module text).
        let kind = |g: &str, k: &str| control(g, k).unwrap().kind;
        for (g, k) in [
            ("[Channel1]", "rate"),
            ("[Channel1]", "volume"),
            ("[EqualizerRack1_[Channel1]_Effect1]", "parameter1"),
            ("[QuickEffectRack1_[Channel1]]", "super1"),
            ("[Master]", "headMix"),
        ] {
            assert_eq!(kind(g, k), Kind::Absolute, "{g} {k}");
        }
    }
}
