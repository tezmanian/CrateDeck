//! Manual beatgrid corrections on a loaded deck.
//!
//! The math lives in [`analysis::grid`] ([`BeatGrid`]); this module applies
//! it to the deck (engine via `Command::SetBeatgrid`, display) and stores the
//! result in the library right away. Every manual change locks the grid so
//! the background analysis does not overwrite it.
//!
//! With a constant grid (one marker) every edit is the same as before. With
//! a variable grid the edits act on the **section** around the play
//! position; later markers keep their place in the music.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use analysis::grid::BeatGrid;
use core_audio::Command;

use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::shortcuts::{deck_letter, DeckAction};

/// A grid edit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridAction {
    /// The play position becomes a downbeat ("the 1").
    DownbeatHere,
    /// The nearest beat moves to the play position (bar count stays).
    BeatHere,
    /// Shift the grid (the section) by milliseconds.
    NudgeMs(f64),
    /// Change the tempo (of the section) by BPM around the play position.
    BpmDelta(f64),
    /// Tempo ×2 (of the section).
    Double,
    /// Tempo ÷2 (of the section).
    Halve,
    /// Set the tempo (typed in) around the play position.
    SetBpm(f64),
    /// One tap of tap tempo.
    Tap,
    /// Back to the result of the analysis (variable if it found one).
    Reset,
    /// Back to a constant grid with the analysed tempo.
    ResetConstant,
    /// Lock (`Some(true)`), unlock (`Some(false)`) or toggle (`None`).
    Lock(Option<bool>),
    /// New marker on the beat at the play position.
    AddMarker,
    /// Remove the marker nearest to the play position.
    RemoveMarker,
    /// Jump to the previous marker.
    PrevMarker,
    /// Jump to the next marker.
    NextMarker,
    /// One constant grid with the mean tempo.
    Simplify,
}

impl GridAction {
    /// Map a shortcut / MIDI action.
    pub fn from_deck_action(a: DeckAction) -> Option<Self> {
        Some(match a {
            DeckAction::GridDownbeat => Self::DownbeatHere,
            DeckAction::GridBeat => Self::BeatHere,
            DeckAction::GridEarlier => Self::NudgeMs(-1.0),
            DeckAction::GridLater => Self::NudgeMs(1.0),
            DeckAction::BpmUp => Self::BpmDelta(0.01),
            DeckAction::BpmDown => Self::BpmDelta(-0.01),
            DeckAction::BpmDouble => Self::Double,
            DeckAction::BpmHalve => Self::Halve,
            DeckAction::TapTempo => Self::Tap,
            DeckAction::GridLock => Self::Lock(None),
            DeckAction::GridMarkerAdd => Self::AddMarker,
            DeckAction::GridMarkerRemove => Self::RemoveMarker,
            DeckAction::GridMarkerPrev => Self::PrevMarker,
            DeckAction::GridMarkerNext => Self::NextMarker,
            _ => return None,
        })
    }
}

/// Monotonic seconds for tap tempo.
fn now_secs() -> f64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Status line text for a grid.
pub fn describe(g: &BeatGrid, pos: f64) -> String {
    if g.is_variable() {
        let (lo, hi) = g.bpm_range();
        tf!(
            "Grid: {:.2} BPM hier, {} Marker ({:.1}–{:.1} BPM)",
            "Grid: {:.2} BPM here, {} markers ({:.1}–{:.1} BPM)",
            g.bpm_at(pos),
            g.markers.len(),
            lo,
            hi
        )
    } else {
        tf!(
            "Grid: {:.2} BPM, Downbeat {:.3} s",
            "Grid: {:.2} BPM, downbeat {:.3} s",
            g.main_bpm(),
            g.first_downbeat()
        )
    }
}

impl CrateDeckApp {
    /// Is the grid of the track on deck `d` locked?
    pub fn grid_locked(&self, d: usize) -> bool {
        self.decks[d]
            .loaded
            .as_ref()
            .and_then(|l| self.library.get(l.id))
            .is_some_and(|t| t.grid_locked)
    }

    /// Did the analysis find a variable grid for the track on deck `d`, or
    /// is its grid variable now? (Then "reset" asks what to reset to.)
    pub fn grid_reset_needs_choice(&self, d: usize) -> bool {
        let Some(l) = self.decks[d].loaded.as_ref() else {
            return false;
        };
        l.grid.is_variable()
            || self
                .library
                .get(l.id)
                .is_some_and(|t| t.auto_markers.len() > 1)
    }

    /// Apply a grid edit to deck `d`. Returns a short message for the
    /// status line (or an error).
    pub fn grid_action(&mut self, d: usize, action: GridAction) -> Result<String, String> {
        let Some(l) = self.decks.get(d).and_then(|x| x.loaded.as_ref()) else {
            return Err(tf!(
                "Deck {}: kein Track geladen",
                "Deck {}: no track loaded",
                deck_letter(d)
            ));
        };
        let id = l.id;
        let pos = self.decks[d].disp_pos.max(0.0);
        let current = (!l.grid.is_empty()).then(|| (*l.grid).clone());

        let new = match action {
            GridAction::Lock(want) => {
                let locked = want.unwrap_or(!self.grid_locked(d));
                if id != 0 {
                    self.library
                        .set_grid_locked(id, locked)
                        .map_err(|e| e.to_string())?;
                }
                return Ok(if locked {
                    tr("Grid gesperrt").into()
                } else {
                    tr("Grid entsperrt").into()
                });
            }
            GridAction::PrevMarker | GridAction::NextMarker => {
                let g = current.ok_or_else(|| tr("Kein Beatgrid").to_string())?;
                let to = if action == GridAction::PrevMarker {
                    g.prev_marker(pos)
                } else {
                    g.next_marker(pos)
                };
                let Some(t) = to else {
                    return Err(tr("Kein weiterer Marker").into());
                };
                self.engine.send(Command::Seek {
                    deck: d,
                    seconds: t,
                });
                return Ok(tf!("Marker bei {:.3} s", "Marker at {:.3} s", t));
            }
            GridAction::Reset | GridAction::ResetConstant => {
                self.decks[d].tap.reset();
                if id == 0 {
                    return Err(tr("Nur für Tracks aus der Bibliothek").into());
                }
                let restored = if action == GridAction::Reset {
                    self.library.reset_grid(id)
                } else {
                    self.library.reset_grid_constant(id)
                }
                .map_err(|e| e.to_string())?;
                match restored {
                    Some(_) => self
                        .library
                        .get(id)
                        .map(|t| t.beat_grid())
                        .unwrap_or_default(),
                    None => {
                        // Never analysed by us: analyse now; the result is
                        // applied because the grid follows the analysis again.
                        if let Some(t) = self.library.get(id) {
                            let (p, opts) = (t.path.clone(), self.bpm_options());
                            let ctx = self.egui_ctx.clone();
                            self.analyzer.queue(id, p, opts, &ctx);
                        }
                        return Ok(tr("Grid zurückgesetzt – Analyse läuft").into());
                    }
                }
            }
            GridAction::Tap => {
                let t = now_secs();
                let Some(bpm) = self.decks[d].tap.tap(t) else {
                    return Ok(tf!(
                        "Tap {} – mindestens 4 Taps",
                        "Tap {} – at least 4 taps",
                        self.decks[d].tap.count()
                    ));
                };
                match current {
                    Some(g) => g.with_bpm_at(bpm, pos),
                    None => BeatGrid::constant(bpm, pos),
                }
            }
            GridAction::SetBpm(bpm) => match current {
                Some(g) => g.with_bpm_at(bpm, pos),
                None => BeatGrid::constant(bpm, pos),
            },
            other => {
                let Some(g) = current else {
                    return Err(tr("Kein BPM – zuerst BPM eingeben oder tappen").into());
                };
                match other {
                    GridAction::DownbeatHere => g.downbeat_here(pos),
                    GridAction::BeatHere => g.beat_here(pos),
                    GridAction::NudgeMs(ms) => g.nudged(pos, ms / 1000.0),
                    GridAction::BpmDelta(b) => g.adjust_bpm(b, pos),
                    GridAction::Double => g.doubled_at(pos),
                    GridAction::Halve => g.halved_at(pos),
                    GridAction::Simplify => g.simplified(),
                    GridAction::AddMarker => {
                        let n = g.with_marker_at(pos);
                        if n.markers.len() == g.markers.len() {
                            return Err(tr("Hier liegt schon ein Marker").into());
                        }
                        n
                    }
                    GridAction::RemoveMarker => g.without_marker_near(pos).ok_or_else(|| {
                        tr("Ein konstantes Raster hat nur einen Marker").to_string()
                    })?,
                    _ => g,
                }
            }
        };
        let manual = !matches!(action, GridAction::Reset | GridAction::ResetConstant);
        self.apply_grid(d, &new, manual)?;
        Ok(match action {
            GridAction::AddMarker => tf!(
                "Marker gesetzt – {} Marker",
                "Marker added – {} markers",
                new.markers.len()
            ),
            GridAction::RemoveMarker => tf!(
                "Marker gelöscht – {} Marker",
                "Marker removed – {} markers",
                new.markers.len()
            ),
            _ => describe(&new, pos),
        })
    }

    /// Put a grid on the deck (display + engine) and into the library.
    fn apply_grid(&mut self, d: usize, g: &BeatGrid, manual: bool) -> Result<(), String> {
        let Some(l) = self.decks[d].loaded.as_ref() else {
            return Ok(());
        };
        let id = l.id;
        let shared = Arc::new(g.clone());
        // The same track may be loaded on other decks too.
        for o in 0..self.decks.len() {
            let Some(ol) = self.decks[o].loaded.as_mut() else {
                continue;
            };
            if o != d && (id == 0 || ol.id != id) {
                continue;
            }
            ol.bpm = g.main_bpm_over(ol.duration);
            ol.grid_offset = g.first_downbeat();
            ol.grid = shared.clone();
            let tid = ol.buffer.id;
            self.engine.send(Command::SetBeatgrid {
                deck: o,
                track_id: tid,
                grid: shared.clone(),
            });
        }
        if id != 0 && manual {
            self.library
                .set_manual_beat_grid(id, g)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Drag the grid on the waveform: moves the section around the play
    /// position live (display + engine) and is saved once on release.
    pub fn grid_drag(&mut self, d: usize, seconds: f64, done: bool) {
        let Some(l) = self.decks[d].loaded.as_ref() else {
            return;
        };
        if l.grid.is_empty() {
            return;
        }
        let pos = self.decks[d].disp_pos.max(0.0);
        let g = l.grid.nudged(pos, seconds);
        if !done {
            if let Some(l) = self.decks[d].loaded.as_mut() {
                l.bpm = g.main_bpm_over(l.duration);
                l.grid_offset = g.first_downbeat();
                l.grid = Arc::new(g);
                let tid = l.buffer.id;
                self.engine.send(Command::SetBeatgrid {
                    deck: d,
                    track_id: tid,
                    grid: l.grid.clone(),
                });
            }
            return;
        }
        match self.apply_grid(d, &g, true) {
            Ok(()) => self.set_status(
                tf!("Grid verschoben: {}", "Grid moved: {}", describe(&g, pos)),
                false,
            ),
            Err(e) => self.set_status(e, true),
        }
    }

    /// Run a grid edit and show the outcome in the status line.
    pub fn grid_action_status(&mut self, d: usize, action: GridAction) {
        match self.grid_action(d, action) {
            Ok(m) => self.set_status(m, false),
            Err(e) => self.set_status(e, true),
        }
    }
}
