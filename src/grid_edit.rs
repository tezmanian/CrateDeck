//! Manual beatgrid corrections on a loaded deck.
//!
//! The math lives in [`analysis::grid`]; this module applies it to the deck
//! (engine via `Command::SetBeatgrid`, display) and stores the result in the
//! library right away. Every manual change locks the grid so the background
//! analysis does not overwrite it.

use std::sync::OnceLock;
use std::time::Instant;

use analysis::grid::Grid;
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
    /// Shift the grid by milliseconds.
    NudgeMs(f64),
    /// Change the tempo by BPM around the play position.
    BpmDelta(f64),
    /// Tempo ×2.
    Double,
    /// Tempo ÷2.
    Halve,
    /// Set the tempo (typed in) around the play position.
    SetBpm(f64),
    /// One tap of tap tempo.
    Tap,
    /// Back to the automatic analysis.
    Reset,
    /// Lock (`Some(true)`), unlock (`Some(false)`) or toggle (`None`).
    Lock(Option<bool>),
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
            _ => return None,
        })
    }
}

/// Monotonic seconds for tap tempo.
fn now_secs() -> f64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64()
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
        let current = (l.bpm > 0.0).then(|| Grid::new(l.bpm, l.grid_offset));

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
            GridAction::Reset => {
                self.decks[d].tap.reset();
                if id == 0 {
                    return Err(tr("Nur für Tracks aus der Bibliothek").into());
                }
                match self.library.reset_grid(id).map_err(|e| e.to_string())? {
                    Some((bpm, off)) => Grid::new(bpm, off),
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
                    None => Grid::new(bpm, pos),
                }
            }
            GridAction::SetBpm(bpm) => match current {
                Some(g) => g.with_bpm_at(bpm, pos),
                None => Grid::new(bpm, pos),
            },
            other => {
                let Some(g) = current else {
                    return Err(tr("Kein BPM – zuerst BPM eingeben oder tappen").into());
                };
                match other {
                    GridAction::DownbeatHere => g.downbeat_here(pos),
                    GridAction::BeatHere => g.beat_here(pos),
                    GridAction::NudgeMs(ms) => g.nudge_ms(ms),
                    GridAction::BpmDelta(b) => g.adjust_bpm(b, pos),
                    GridAction::Double => g.doubled(),
                    GridAction::Halve => g.halved(),
                    _ => g,
                }
            }
        };
        self.apply_grid(d, new, action != GridAction::Reset)?;
        Ok(tf!(
            "Grid: {:.2} BPM, Downbeat {:.3} s",
            "Grid: {:.2} BPM, downbeat {:.3} s",
            new.bpm,
            new.offset
        ))
    }

    /// Put a grid on the deck (display + engine) and into the library.
    fn apply_grid(&mut self, d: usize, g: Grid, manual: bool) -> Result<(), String> {
        let Some(l) = self.decks[d].loaded.as_mut() else {
            return Ok(());
        };
        l.bpm = g.bpm;
        l.grid_offset = g.offset;
        let id = l.id;
        self.engine.send(Command::SetBeatgrid {
            deck: d,
            track_id: l.buffer.id,
            bpm: g.bpm,
            grid_offset: g.offset,
        });
        // The same track may be loaded on the other deck too.
        for o in 0..self.decks.len() {
            if o == d {
                continue;
            }
            if let Some(ol) = self.decks[o]
                .loaded
                .as_mut()
                .filter(|ol| id != 0 && ol.id == id)
            {
                ol.bpm = g.bpm;
                ol.grid_offset = g.offset;
                let tid = ol.buffer.id;
                self.engine.send(Command::SetBeatgrid {
                    deck: o,
                    track_id: tid,
                    bpm: g.bpm,
                    grid_offset: g.offset,
                });
            }
        }
        if id != 0 && manual {
            self.library
                .set_manual_grid(id, g.bpm, g.offset)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Drag the grid on the waveform: moves live (display + engine) and is
    /// saved to the library once on release.
    pub fn grid_drag(&mut self, d: usize, seconds: f64, done: bool) {
        let Some(l) = self.decks[d].loaded.as_ref() else {
            return;
        };
        if l.bpm <= 0.0 {
            return;
        }
        let g = Grid::new(l.bpm, l.grid_offset + seconds);
        if !done {
            if let Some(l) = self.decks[d].loaded.as_mut() {
                l.bpm = g.bpm;
                l.grid_offset = g.offset;
                let tid = l.buffer.id;
                self.engine.send(Command::SetBeatgrid {
                    deck: d,
                    track_id: tid,
                    bpm: g.bpm,
                    grid_offset: g.offset,
                });
            }
            return;
        }
        match self.apply_grid(d, g, true) {
            Ok(()) => self.set_status(
                tf!(
                    "Grid verschoben: Downbeat {:.3} s",
                    "Grid moved: downbeat {:.3} s",
                    g.offset
                ),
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
