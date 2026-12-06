//! Actions shared by keyboard shortcuts and MIDI buttons, plus key-combo
//! parsing/formatting.

use crate::i18n::tr;
use std::collections::BTreeMap;

use eframe::egui::{Key, Modifiers};

/// Per-deck actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeckAction {
    /// Play/pause.
    Play,
    /// Cue (held).
    Cue,
    /// Sync on/off.
    Sync,
    /// Keylock on/off.
    Keylock,
    /// Headphone cue on/off.
    Pfl,
    /// Hot cue pad 0..8.
    HotCue(u8),
    /// Auto loop with the selected length.
    AutoLoop,
    /// Halve loop.
    LoopHalve,
    /// Double loop.
    LoopDouble,
    /// Loop in.
    LoopIn,
    /// Loop out.
    LoopOut,
    /// Reloop / exit.
    Reloop,
    /// Beat jump forward.
    JumpFwd,
    /// Beat jump back.
    JumpBack,
    /// Load the selected library track.
    Load,
    /// Temporary speed up (held).
    BendUp,
    /// Temporary slow down (held).
    BendDown,
    /// Stem 0..4 (vocals, drums, bass, melody) mute / on.
    StemMute(u8),
    /// Key shift −1 semitone.
    KeyDown,
    /// Key shift +1 semitone.
    KeyUp,
    /// Key shift back to 0.
    KeyReset,
    /// Match the key of the other deck.
    KeySync,
    /// Beatgrid: the play position becomes a downbeat.
    GridDownbeat,
    /// Beatgrid: the nearest beat moves to the play position.
    GridBeat,
    /// Beatgrid 1 ms earlier.
    GridEarlier,
    /// Beatgrid 1 ms later.
    GridLater,
    /// Grid tempo +0.01 BPM.
    BpmUp,
    /// Grid tempo −0.01 BPM.
    BpmDown,
    /// Grid tempo ×2.
    BpmDouble,
    /// Grid tempo ÷2.
    BpmHalve,
    /// Tap tempo.
    TapTempo,
    /// Lock/unlock the grid.
    GridLock,
    /// Grid marker on the beat at the play position.
    GridMarkerAdd,
    /// Remove the grid marker nearest to the play position.
    GridMarkerRemove,
    /// Jump to the previous grid marker.
    GridMarkerPrev,
    /// Jump to the next grid marker.
    GridMarkerNext,
    /// Jog wheel top touched (held): scratch mode.
    JogTouch,
    /// SLIP on/off.
    Slip,
    /// REVERSE on/off.
    Reverse,
    /// CENSOR (held).
    Censor,
    /// BRAKE to a stop.
    Brake,
    /// SPINBACK to a stop.
    Spinback,
    /// Loop roll (held), index into [`ROLL_SIZES`].
    Roll(u8),
    /// Mix Point Link from this deck on/off.
    MixLink,
    /// Play from the cue point (stutter).
    Stutter,
    /// Back to the start of the track.
    ToStart,
    /// This deck is the sync master.
    SyncMaster,
    /// Delete hot cue `n` (0-based).
    HotCueClear(u8),
    /// Auto-loop of the beats in [`BEATLOOP_SIZES`] (index; toggles).
    BeatLoop(u8),
}

/// Loop sizes of the `BeatLoop` actions, in beats, with the names Mixxx uses
/// (`beatloop_0.5_toggle`).
pub const BEATLOOP_SIZES: [(&str, f64); 12] = [
    ("0.03125", 1.0 / 32.0),
    ("0.0625", 1.0 / 16.0),
    ("0.125", 0.125),
    ("0.25", 0.25),
    ("0.5", 0.5),
    ("1", 1.0),
    ("2", 2.0),
    ("4", 4.0),
    ("8", 8.0),
    ("16", 16.0),
    ("32", 32.0),
    ("64", 64.0),
];

/// Loop roll lengths of the MIDI/keyboard actions (beats).
pub const ROLL_SIZES: [f64; 5] = [1.0 / 16.0, 1.0 / 8.0, 0.25, 0.5, 1.0];

/// Every action that can be bound to a key or MIDI button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Deck action.
    Deck(usize, DeckAction),
    /// Crossfader a step to the left.
    XfaderLeft,
    /// Crossfader a step to the right.
    XfaderRight,
    /// Crossfader to the centre.
    XfaderCenter,
    /// Previous library row.
    LibUp,
    /// Next library row.
    LibDown,
    /// Focus the search field.
    FocusSearch,
    /// Start/stop recording.
    ToggleRecord,
    /// Sandbox on/off.
    Sandbox,
    /// Effect unit on/off.
    FxToggle(usize),
    /// Sampler slot 0..16 (press = trigger, release = gate release).
    SamplerSlot(u8),
    /// Stop all sampler slots.
    SamplerStopAll,
    /// Switch the sampler page (slots 1–8 / 9–16).
    SamplerPage,
    /// Start/stop a sample recording.
    SampleRecord,
    /// Controller side 0 (left: A/C) or 1 (right: B/D) switches decks.
    SideToggle(u8),
    /// Automix start / pause / resume.
    AutomixToggle,
    /// Automix: transition now (from the next bar).
    AutomixSkip,
    /// Automix: choose the next track again.
    AutomixReselect,
    /// Beatgrid in the waveforms on/off.
    GridToggle,
    /// Choose the channel effect of all channel knobs (index into
    /// [`core_audio::color_fx::ChannelFx::ALL`]).
    ChannelFx(u8),
    /// Next channel effect.
    ChannelFxNext,
    /// Effect unit (0-based) on/off for deck (0-based).
    FxAssign(u8, u8),
    /// Slot `k` (0..3) of an effect unit: CrateDeck has one effect per unit,
    /// the three slots stand for Echo, Reverb and Flanger. Switches the
    /// unit to that effect and on; again switches it off.
    FxEffect(u8, u8),
    /// Next effect of a unit.
    FxNext(u8),
    /// Library sidebar: previous (−1) / next (+1) source.
    SidebarStep(i8),
}

const DECK_ACTIONS: [DeckAction; 61] = [
    DeckAction::Play,
    DeckAction::Cue,
    DeckAction::Sync,
    DeckAction::Keylock,
    DeckAction::Pfl,
    DeckAction::HotCue(0),
    DeckAction::HotCue(1),
    DeckAction::HotCue(2),
    DeckAction::HotCue(3),
    DeckAction::HotCue(4),
    DeckAction::HotCue(5),
    DeckAction::HotCue(6),
    DeckAction::HotCue(7),
    DeckAction::AutoLoop,
    DeckAction::LoopHalve,
    DeckAction::LoopDouble,
    DeckAction::LoopIn,
    DeckAction::LoopOut,
    DeckAction::Reloop,
    DeckAction::JumpFwd,
    DeckAction::JumpBack,
    DeckAction::Load,
    DeckAction::BendUp,
    DeckAction::BendDown,
    DeckAction::StemMute(0),
    DeckAction::StemMute(1),
    DeckAction::StemMute(2),
    DeckAction::StemMute(3),
    DeckAction::KeyDown,
    DeckAction::KeyUp,
    DeckAction::KeyReset,
    DeckAction::KeySync,
    DeckAction::GridDownbeat,
    DeckAction::GridBeat,
    DeckAction::GridEarlier,
    DeckAction::GridLater,
    DeckAction::BpmUp,
    DeckAction::BpmDown,
    DeckAction::BpmDouble,
    DeckAction::BpmHalve,
    DeckAction::TapTempo,
    DeckAction::GridLock,
    DeckAction::GridMarkerAdd,
    DeckAction::GridMarkerRemove,
    DeckAction::GridMarkerPrev,
    DeckAction::GridMarkerNext,
    DeckAction::JogTouch,
    DeckAction::Slip,
    DeckAction::Reverse,
    DeckAction::Censor,
    DeckAction::Brake,
    DeckAction::Spinback,
    DeckAction::Roll(0),
    DeckAction::Roll(1),
    DeckAction::Roll(2),
    DeckAction::Roll(3),
    DeckAction::Roll(4),
    DeckAction::MixLink,
    DeckAction::Stutter,
    DeckAction::ToStart,
    DeckAction::SyncMaster,
];

impl DeckAction {
    fn id(self) -> String {
        match self {
            DeckAction::Play => "play".into(),
            DeckAction::Cue => "cue".into(),
            DeckAction::Sync => "sync".into(),
            DeckAction::Keylock => "keylock".into(),
            DeckAction::Pfl => "pfl".into(),
            DeckAction::HotCue(i) => format!("hotcue{}", i + 1),
            DeckAction::AutoLoop => "autoloop".into(),
            DeckAction::LoopHalve => "loop_halve".into(),
            DeckAction::LoopDouble => "loop_double".into(),
            DeckAction::LoopIn => "loop_in".into(),
            DeckAction::LoopOut => "loop_out".into(),
            DeckAction::Reloop => "reloop".into(),
            DeckAction::JumpFwd => "jump_fwd".into(),
            DeckAction::JumpBack => "jump_back".into(),
            DeckAction::Load => "load".into(),
            DeckAction::BendUp => "bend_up".into(),
            DeckAction::BendDown => "bend_down".into(),
            DeckAction::StemMute(k) => {
                format!("stem_{}_mute", crate::control::STEM_IDS[k as usize % 4])
            }
            DeckAction::KeyDown => "key_down".into(),
            DeckAction::KeyUp => "key_up".into(),
            DeckAction::KeyReset => "key_reset".into(),
            DeckAction::KeySync => "key_sync".into(),
            DeckAction::GridDownbeat => "grid_downbeat".into(),
            DeckAction::GridBeat => "grid_beat".into(),
            DeckAction::GridEarlier => "grid_earlier".into(),
            DeckAction::GridLater => "grid_later".into(),
            DeckAction::BpmUp => "bpm_up".into(),
            DeckAction::BpmDown => "bpm_down".into(),
            DeckAction::BpmDouble => "bpm_double".into(),
            DeckAction::BpmHalve => "bpm_halve".into(),
            DeckAction::TapTempo => "tap".into(),
            DeckAction::GridLock => "grid_lock".into(),
            DeckAction::GridMarkerAdd => "grid_marker_add".into(),
            DeckAction::GridMarkerRemove => "grid_marker_remove".into(),
            DeckAction::GridMarkerPrev => "grid_marker_prev".into(),
            DeckAction::GridMarkerNext => "grid_marker_next".into(),
            DeckAction::JogTouch => "jog_touch".into(),
            DeckAction::Slip => "slip".into(),
            DeckAction::Reverse => "reverse".into(),
            DeckAction::Censor => "censor".into(),
            DeckAction::Brake => "brake".into(),
            DeckAction::Spinback => "spinback".into(),
            DeckAction::MixLink => "mix_link".into(),
            DeckAction::Stutter => "stutter".into(),
            DeckAction::ToStart => "to_start".into(),
            DeckAction::SyncMaster => "sync_master".into(),
            DeckAction::HotCueClear(i) => format!("hotcue{}_clear", i + 1),
            DeckAction::BeatLoop(i) => format!("beatloop_{}", BEATLOOP_SIZES[i as usize % 12].0),
            DeckAction::Roll(i) => format!(
                "roll_{}",
                crate::ui::deck::beats_label(ROLL_SIZES[i as usize % 5]).replace('/', "_")
            ),
        }
    }

    fn label(self) -> String {
        match self {
            DeckAction::Play => tr("Play/Pause").into(),
            DeckAction::Cue => "Cue".into(),
            DeckAction::Sync => tr("Sync").into(),
            DeckAction::Keylock => tr("Keylock").into(),
            DeckAction::Pfl => tr("Vorhören (PFL)").into(),
            DeckAction::HotCue(i) => format!("Hot Cue {}", i + 1),
            DeckAction::AutoLoop => tr("Auto-Loop").into(),
            DeckAction::LoopHalve => tr("Loop halbieren").into(),
            DeckAction::LoopDouble => tr("Loop verdoppeln").into(),
            DeckAction::LoopIn => tr("Loop In").into(),
            DeckAction::LoopOut => tr("Loop Out").into(),
            DeckAction::Reloop => tr("Reloop/Exit").into(),
            DeckAction::JumpFwd => tr("Beat Jump vor").into(),
            DeckAction::JumpBack => tr("Beat Jump zurück").into(),
            DeckAction::Load => tr("Track laden").into(),
            DeckAction::BendUp => tr("Pitch Bend +").into(),
            DeckAction::BendDown => tr("Pitch Bend −").into(),
            DeckAction::KeyDown => "Key Shift −1".into(),
            DeckAction::KeyUp => "Key Shift +1".into(),
            DeckAction::KeyReset => "Key Shift Reset".into(),
            DeckAction::KeySync => "Key Sync".into(),
            DeckAction::StemMute(k) => tf!(
                "Stem {} stumm/an",
                "Stem {} mute/on",
                tr(crate::ui::deck::STEM_LONG[k as usize % 4])
            ),
            DeckAction::GridDownbeat => tr("Grid: Downbeat hier").into(),
            DeckAction::GridBeat => tr("Grid: Beat hier").into(),
            DeckAction::GridEarlier => tr("Grid: 1 ms früher").into(),
            DeckAction::GridLater => tr("Grid: 1 ms später").into(),
            DeckAction::BpmUp => tr("Grid: BPM +0,01").into(),
            DeckAction::BpmDown => tr("Grid: BPM −0,01").into(),
            DeckAction::BpmDouble => tr("Grid: BPM ×2").into(),
            DeckAction::BpmHalve => tr("Grid: BPM ÷2").into(),
            DeckAction::TapTempo => tr("Tap Tempo").into(),
            DeckAction::GridLock => tr("Grid sperren/entsperren").into(),
            DeckAction::GridMarkerAdd => tr("Grid: Marker hier setzen").into(),
            DeckAction::GridMarkerRemove => tr("Grid: Marker löschen").into(),
            DeckAction::GridMarkerPrev => tr("Grid: zum vorherigen Marker").into(),
            DeckAction::GridMarkerNext => tr("Grid: zum nächsten Marker").into(),
            DeckAction::JogTouch => tr("Jog berühren (Scratch)").into(),
            DeckAction::Slip => tr("Slip ein/aus").into(),
            DeckAction::Reverse => tr("Reverse ein/aus").into(),
            DeckAction::Censor => tr("Censor (halten)").into(),
            DeckAction::Brake => "Brake".into(),
            DeckAction::Spinback => "Spinback".into(),
            DeckAction::MixLink => tr("Mix Point Link setzen/aufheben").into(),
            DeckAction::Stutter => tr("Stutter (Play ab Cue)").into(),
            DeckAction::ToStart => tr("Zum Anfang des Tracks").into(),
            DeckAction::SyncMaster => tr("Sync-Master").into(),
            DeckAction::HotCueClear(i) => format!("Hot Cue {} löschen", i + 1),
            DeckAction::BeatLoop(i) => format!("Loop {} Beats", BEATLOOP_SIZES[i as usize % 12].0),
            DeckAction::Roll(i) => format!(
                "Roll {}",
                crate::ui::deck::beats_label(ROLL_SIZES[i as usize % 5])
            ),
        }
    }

    /// Actions that react to press *and* release.
    pub fn is_momentary(self) -> bool {
        matches!(
            self,
            DeckAction::Cue
                | DeckAction::BendUp
                | DeckAction::BendDown
                | DeckAction::JogTouch
                | DeckAction::Censor
                | DeckAction::Roll(_)
                | DeckAction::HotCue(_)
        )
    }
}

/// Deck letter for display.
pub fn deck_letter(d: usize) -> char {
    (b'A' + d as u8) as char
}

impl Action {
    /// Actions that exist for MIDI targets and scripts but are not listed in
    /// the keyboard settings (many of them, rarely wanted on a key).
    pub fn extra() -> Vec<Action> {
        let mut v = Vec::new();
        for d in 0..core_audio::NUM_DECKS {
            for i in 0..8u8 {
                v.push(Action::Deck(d, DeckAction::HotCueClear(i)));
            }
            for i in 0..BEATLOOP_SIZES.len() as u8 {
                v.push(Action::Deck(d, DeckAction::BeatLoop(i)));
            }
        }
        for u in 0..2u8 {
            for d in 0..core_audio::NUM_DECKS as u8 {
                v.push(Action::FxAssign(u, d));
            }
            for k in 0..3u8 {
                v.push(Action::FxEffect(u, k));
            }
            v.push(Action::FxNext(u));
        }
        v.push(Action::SidebarStep(-1));
        v.push(Action::SidebarStep(1));
        v
    }

    /// All actions in display order.
    pub fn all() -> Vec<Action> {
        let mut v = Vec::new();
        for d in 0..core_audio::NUM_DECKS {
            for a in DECK_ACTIONS {
                v.push(Action::Deck(d, a));
            }
        }
        v.extend([
            Action::XfaderLeft,
            Action::XfaderCenter,
            Action::XfaderRight,
            Action::LibUp,
            Action::LibDown,
            Action::FocusSearch,
            Action::ToggleRecord,
            Action::Sandbox,
            Action::FxToggle(0),
            Action::FxToggle(1),
        ]);
        for k in 0..core_audio::params::SAMPLER_SLOTS as u8 {
            v.push(Action::SamplerSlot(k));
        }
        v.extend([
            Action::SamplerStopAll,
            Action::SamplerPage,
            Action::SampleRecord,
            Action::SideToggle(0),
            Action::SideToggle(1),
            Action::AutomixToggle,
            Action::AutomixSkip,
            Action::AutomixReselect,
            Action::GridToggle,
            Action::ChannelFxNext,
        ]);
        for k in 0..core_audio::color_fx::ChannelFx::ALL.len() as u8 {
            v.push(Action::ChannelFx(k));
        }
        v
    }

    /// Stable id used in config files and MIDI mappings (`"deck1.play"`).
    pub fn id(self) -> String {
        match self {
            Action::Deck(d, a) => format!("deck{}.{}", d + 1, a.id()),
            Action::XfaderLeft => "mixer.xfader_left".into(),
            Action::XfaderRight => "mixer.xfader_right".into(),
            Action::XfaderCenter => "mixer.xfader_center".into(),
            Action::LibUp => "library.up".into(),
            Action::LibDown => "library.down".into(),
            Action::FocusSearch => "library.search".into(),
            Action::ToggleRecord => "master.record".into(),
            Action::Sandbox => "sandbox".into(),
            Action::FxToggle(u) => format!("fx{}.on", u + 1),
            Action::FxAssign(u, d) => format!("fx{}.assign_deck{}", u + 1, d + 1),
            Action::FxEffect(u, k) => format!("fx{}.effect{}", u + 1, k + 1),
            Action::FxNext(u) => format!("fx{}.next_effect", u + 1),
            Action::SidebarStep(s) => {
                if s < 0 {
                    "library.sidebar_prev".into()
                } else {
                    "library.sidebar_next".into()
                }
            }
            Action::SamplerSlot(k) => format!("sampler.slot{}", k + 1),
            Action::SamplerStopAll => "sampler.stop_all".into(),
            Action::SamplerPage => "sampler.page".into(),
            Action::SampleRecord => "sampler.record".into(),
            Action::SideToggle(s) => {
                if s == 0 {
                    "side.left".into()
                } else {
                    "side.right".into()
                }
            }
            Action::AutomixToggle => "automix.toggle".into(),
            Action::AutomixSkip => "automix.skip".into(),
            Action::AutomixReselect => "automix.reselect".into(),
            Action::GridToggle => "view.grid".into(),
            Action::ChannelFx(k) => format!(
                "mixer.channel_fx_{}",
                core_audio::color_fx::ChannelFx::from_u32(k as u32).id()
            ),
            Action::ChannelFxNext => "mixer.channel_fx_next".into(),
        }
    }

    /// Human readable label.
    pub fn label(self) -> String {
        match self {
            Action::Deck(d, a) => tf!("Deck {} – {}", "Deck {} – {}", deck_letter(d), a.label()),
            Action::XfaderLeft => tr("Crossfader nach links").into(),
            Action::XfaderRight => tr("Crossfader nach rechts").into(),
            Action::XfaderCenter => tr("Crossfader Mitte").into(),
            Action::LibUp => tr("Bibliothek: vorheriger Track").into(),
            Action::LibDown => tr("Bibliothek: nächster Track").into(),
            Action::FocusSearch => tr("Suche fokussieren").into(),
            Action::ToggleRecord => tr("Aufnahme starten/stoppen").into(),
            Action::Sandbox => tr("Sandbox ein/aus").into(),
            Action::FxToggle(u) => tf!("FX {} ein/aus", "FX {} on/off", u + 1),
            Action::FxAssign(u, d) => tf!(
                "FX {} auf Deck {}",
                "FX {} on deck {}",
                u + 1,
                deck_letter(d as usize)
            ),
            Action::FxEffect(u, k) => tf!("FX {} Effekt {}", "FX {} effect {}", u + 1, k + 1),
            Action::FxNext(u) => tf!("FX {}: nächster Effekt", "FX {}: next effect", u + 1),
            Action::SidebarStep(s) => {
                if s < 0 {
                    tr("Seitenleiste: vorherige Quelle").into()
                } else {
                    tr("Seitenleiste: nächste Quelle").into()
                }
            }
            Action::SamplerSlot(k) => format!("Sampler {}", k + 1),
            Action::SamplerStopAll => tr("Sampler: alle stoppen").into(),
            Action::SamplerPage => tr("Sampler: Seite umschalten").into(),
            Action::SampleRecord => tr("Sample aufnehmen").into(),
            Action::SideToggle(0) => tr("Seite links: A/C umschalten").into(),
            Action::SideToggle(_) => tr("Seite rechts: B/D umschalten").into(),
            Action::AutomixToggle => tr("Automix: Start/Pause").into(),
            Action::AutomixSkip => tr("Automix: Übergang jetzt").into(),
            Action::AutomixReselect => tr("Automix: nächsten Track neu wählen").into(),
            Action::GridToggle => tr("Beatgrid ein/aus").into(),
            Action::ChannelFx(k) => tf!(
                "Kanal-FX: {}",
                "Channel FX: {}",
                core_audio::color_fx::ChannelFx::from_u32(k as u32).name()
            ),
            Action::ChannelFxNext => tr("Kanal-FX: nächster Effekt").into(),
        }
    }

    /// Parse an id.
    pub fn from_id(id: &str) -> Option<Action> {
        Action::all()
            .into_iter()
            .chain(Action::extra())
            .find(|a| a.id() == id)
    }

    /// Does the action react to the release as well?
    pub fn is_momentary(self) -> bool {
        matches!(self, Action::Deck(_, a) if a.is_momentary())
            || matches!(self, Action::SamplerSlot(_))
    }
}

/// A key with modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCombo {
    /// The key.
    pub key: Key,
    /// Shift held.
    pub shift: bool,
    /// Ctrl/Cmd held.
    pub command: bool,
    /// Alt held.
    pub alt: bool,
}

impl KeyCombo {
    /// Parse `"Shift+Ctrl+A"`.
    pub fn parse(s: &str) -> Option<Self> {
        let mut shift = false;
        let mut command = false;
        let mut alt = false;
        let mut key = None;
        for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "shift" => shift = true,
                "ctrl" | "cmd" | "command" | "strg" => command = true,
                "alt" => alt = true,
                _ => key = Key::from_name(part),
            }
        }
        Some(Self {
            key: key?,
            shift,
            command,
            alt,
        })
    }

    /// Does this combo match a key event?
    pub fn matches(&self, key: Key, m: Modifiers) -> bool {
        self.key == key && self.shift == m.shift && self.command == m.command && self.alt == m.alt
    }

    /// Build from an event.
    pub fn from_event(key: Key, m: Modifiers) -> Self {
        Self {
            key,
            shift: m.shift,
            command: m.command,
            alt: m.alt,
        }
    }
}

impl std::fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.command {
            write!(f, "Ctrl+")?;
        }
        if self.alt {
            write!(f, "Alt+")?;
        }
        if self.shift {
            write!(f, "Shift+")?;
        }
        write!(f, "{}", self.key.name())
    }
}

/// Default key bindings.
pub fn default_shortcuts() -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let mut put = |a: Action, k: &str| {
        m.insert(a.id(), k.to_string());
    };
    use DeckAction::*;
    // Deck A – left hand.
    put(Action::Deck(0, Cue), "Q");
    put(Action::Deck(0, Play), "W");
    put(Action::Deck(0, Sync), "E");
    put(Action::Deck(0, Keylock), "R");
    put(Action::Deck(0, Pfl), "F");
    put(Action::Deck(0, AutoLoop), "A");
    put(Action::Deck(0, LoopHalve), "S");
    put(Action::Deck(0, LoopDouble), "D");
    put(Action::Deck(0, JumpBack), "Z");
    put(Action::Deck(0, JumpFwd), "X");
    put(Action::Deck(0, BendDown), "T");
    put(Action::Deck(0, BendUp), "G");
    put(Action::Deck(0, Load), "Shift+ArrowLeft");
    // Deck B – right hand.
    put(Action::Deck(1, Cue), "I");
    put(Action::Deck(1, Play), "O");
    put(Action::Deck(1, Sync), "P");
    put(Action::Deck(1, Keylock), "U");
    put(Action::Deck(1, Pfl), "H");
    put(Action::Deck(1, AutoLoop), "J");
    put(Action::Deck(1, LoopHalve), "K");
    put(Action::Deck(1, LoopDouble), "L");
    put(Action::Deck(1, JumpBack), "N");
    put(Action::Deck(1, JumpFwd), "M");
    put(Action::Deck(1, BendDown), "Y");
    put(Action::Deck(1, BendUp), "B");
    put(Action::Deck(1, Load), "Shift+ArrowRight");
    // Beatgrid: only combinations that are free by default.
    put(Action::Deck(0, TapTempo), "Alt+T");
    put(Action::Deck(1, TapTempo), "Alt+Y");
    put(Action::Deck(0, GridDownbeat), "Alt+Q");
    put(Action::Deck(1, GridDownbeat), "Alt+I");
    for i in 0..8u8 {
        let n = ["1", "2", "3", "4", "5", "6", "7", "8"][i as usize];
        put(Action::Deck(0, HotCue(i)), n);
        put(Action::Deck(1, HotCue(i)), &format!("Shift+{n}"));
    }
    put(Action::XfaderLeft, "C");
    put(Action::XfaderCenter, "V");
    put(Action::XfaderRight, "Comma");
    put(Action::LibUp, "ArrowUp");
    put(Action::LibDown, "ArrowDown");
    put(Action::FocusSearch, "Ctrl+F");
    put(Action::ToggleRecord, "Ctrl+R");
    put(Action::Sandbox, "Ctrl+B");
    put(Action::FxToggle(0), "F1");
    put(Action::FxToggle(1), "F2");
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_roundtrip() {
        for a in Action::all() {
            assert_eq!(Action::from_id(&a.id()), Some(a), "{}", a.id());
        }
    }

    #[test]
    fn default_keys_parse_and_are_unique() {
        let m = default_shortcuts();
        let mut seen = Vec::new();
        for (id, k) in &m {
            assert!(Action::from_id(id).is_some(), "{id}");
            let c = KeyCombo::parse(k).unwrap_or_else(|| panic!("{k}"));
            assert!(!seen.contains(&c), "duplicate {k}");
            seen.push(c);
        }
    }

    #[test]
    fn combo_format_parse() {
        let c = KeyCombo::parse("Shift+Ctrl+A").unwrap();
        assert!(c.shift && c.command && !c.alt);
        assert_eq!(KeyCombo::parse(&c.to_string()), Some(c));
    }
}
