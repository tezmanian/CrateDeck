//! What a performance pad does in each pad mode. Used by the pads on screen
//! and by controller pads (`sideN.pad_k`), so both behave the same.

use core_audio::Command;

use crate::app::CrateDeckApp;
use crate::shortcuts::{Action, DeckAction};
use crate::ui::deck::PadMode;

/// Auto-loop sizes of the upper pad row (beats).
pub const LOOP_SIZES: [f64; 4] = [1.0, 2.0, 4.0, 8.0];
/// Loop-roll sizes of the lower pad row in LOOP mode (beats).
pub const LOOP_ROLLS: [f64; 4] = [0.125, 0.25, 0.5, 1.0];
/// Loop-roll sizes of the FX pads 6–8 (beats).
pub const FX_ROLLS: [f64; 3] = [1.0 / 16.0, 0.125, 0.25];
/// Beat jumps of the JUMP pads.
pub const JUMPS: [f64; 8] = [-16.0, -8.0, -4.0, -1.0, 1.0, 4.0, 8.0, 16.0];

/// Grid action of a GRID pad (`coarse` = Shift: 10 ms / 0.1 BPM).
pub fn grid_action(i: usize, coarse: bool) -> crate::grid_edit::GridAction {
    use crate::grid_edit::GridAction;
    let ms = if coarse { 10.0 } else { 1.0 };
    let db = if coarse { 0.1 } else { 0.01 };
    match i {
        0 => GridAction::DownbeatHere,
        1 => GridAction::BeatHere,
        2 => GridAction::NudgeMs(-ms),
        3 => GridAction::NudgeMs(ms),
        4 => GridAction::BpmDelta(-db),
        5 => GridAction::BpmDelta(db),
        6 => GridAction::Halve,
        _ => GridAction::Double,
    }
}

fn roll(app: &mut CrateDeckApp, d: usize, beats: f64, on: bool) {
    if on {
        app.decks[d].roll_beats = beats;
    }
    app.engine.send(Command::LoopRoll {
        deck: d,
        beats: if on { beats } else { app.decks[d].roll_beats },
        on,
    });
}

/// Pad `i` (0..8) of deck `d` pressed (`pressed`) or released, with Shift
/// (`shift`: delete hot cue, half roll, coarse grid steps).
pub fn pad(app: &mut CrateDeckApp, d: usize, i: usize, pressed: bool, shift: bool) {
    if d >= core_audio::NUM_DECKS || i >= 8 {
        return;
    }
    let sh = app.engine.shared.clone();
    let has_track = app.decks[d].loaded.is_some();
    match app.decks[d].pad_mode {
        PadMode::HotCues => {
            if !pressed {
                app.engine.send(Command::HotCueUp { deck: d, index: i });
            } else if shift {
                app.engine.send(Command::DeleteHotCue { deck: d, index: i });
            } else {
                app.engine.send(Command::HotCue { deck: d, index: i });
            }
        }
        PadMode::Loop if i >= 4 => {
            let b = LOOP_ROLLS[i - 4];
            roll(app, d, if shift { b / 2.0 } else { b }, pressed);
        }
        PadMode::Loop => {
            if pressed {
                let b = LOOP_SIZES[i];
                app.ctl.state.loop_beats[d].set(b);
                app.engine.send(Command::AutoLoop { deck: d, beats: b });
            }
        }
        PadMode::Stems => {
            if pressed && sh.deck_status[d].stems_ready.get() {
                stems(app, d, i);
            }
        }
        PadMode::BeatJump => {
            if pressed {
                app.engine.send(Command::BeatJump {
                    deck: d,
                    beats: JUMPS[i],
                });
            }
        }
        PadMode::Fx => match i {
            0 if pressed => {
                app.ctl.perform(Action::Deck(d, DeckAction::Slip), true);
            }
            1 if pressed && has_track => {
                app.ctl.perform(Action::Deck(d, DeckAction::Reverse), true);
            }
            2 => {
                app.ctl
                    .perform(Action::Deck(d, DeckAction::Censor), pressed);
            }
            3 | 4 if pressed => {
                let back = i == 4;
                app.decks[d].last_brake_back = back;
                let a = if back {
                    DeckAction::Spinback
                } else {
                    DeckAction::Brake
                };
                app.ctl.perform(Action::Deck(d, a), true);
            }
            5..=7 => roll(app, d, FX_ROLLS[i - 5], pressed),
            _ => {}
        },
        PadMode::Sampler => {
            let slot = app.sampler.page.min(1) * 8 + i;
            app.engine.send(if pressed {
                Command::SamplerTrigger(slot)
            } else {
                Command::SamplerRelease(slot)
            });
        }
        PadMode::Key => {
            if pressed && app.played_key(d).is_some() {
                match i {
                    0..=6 => app.ctl.set_key_shift(d, i as i32 - 3),
                    _ => app.key_sync_status(d),
                }
            }
        }
        PadMode::Grid => {
            if pressed && has_track {
                app.grid_action_status(d, grid_action(i, shift));
            }
        }
    }
}

/// STEMS pads: 1–4 mute/unmute a stem, 5–8 presets (acapella, instrumental,
/// drums, all); a preset pressed again restores the volumes from before.
fn stems(app: &mut CrateDeckApp, d: usize, i: usize) {
    if i < 4 {
        app.ctl.toggle_stem(d, i);
        return;
    }
    let p = &app.engine.shared.decks[d];
    let gains: [f32; 4] = std::array::from_fn(|k| p.stems[k].get());
    let preset = stem_preset(i);
    let active = gains == preset && i != 7;
    let target = if i == 7 {
        app.decks[d].stem_preset_undo = None;
        [1.0; 4]
    } else if active {
        app.decks[d].stem_preset_undo.take().unwrap_or([1.0; 4])
    } else {
        if app.decks[d].stem_preset_undo.is_none() {
            app.decks[d].stem_preset_undo = Some(gains);
        }
        preset
    };
    for (k, g) in target.iter().enumerate() {
        p.stems[k].set(*g);
    }
}

/// Stem volumes of a preset pad (5–8).
pub fn stem_preset(i: usize) -> [f32; 4] {
    match i {
        4 => [1.0, 0.0, 0.0, 0.0],
        5 => [0.0, 1.0, 1.0, 1.0],
        6 => [0.0, 1.0, 0.0, 0.0],
        _ => [1.0; 4],
    }
}

/// Pad mode from a target suffix (`hotcue`, `loop`, `fx`, `sampler`, …).
pub fn mode_from_id(id: &str) -> Option<PadMode> {
    Some(match id {
        "hotcue" | "hotcues" => PadMode::HotCues,
        "loop" => PadMode::Loop,
        "fx" => PadMode::Fx,
        "sampler" => PadMode::Sampler,
        "stems" => PadMode::Stems,
        "jump" => PadMode::BeatJump,
        "grid" => PadMode::Grid,
        "key" => PadMode::Key,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_ids_and_tables() {
        for (id, m) in [
            ("hotcue", PadMode::HotCues),
            ("loop", PadMode::Loop),
            ("fx", PadMode::Fx),
            ("sampler", PadMode::Sampler),
            ("stems", PadMode::Stems),
            ("jump", PadMode::BeatJump),
            ("grid", PadMode::Grid),
            ("key", PadMode::Key),
        ] {
            assert_eq!(mode_from_id(id), Some(m));
        }
        assert_eq!(mode_from_id("disco"), None);
        assert_eq!(stem_preset(4), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(stem_preset(7), [1.0; 4]);
    }
}
