//! Sandbox, app side: remember what the screen showed, switch the engine,
//! put the screen back afterwards, and ask what to do with cues and grid
//! changes made meanwhile (library data).

use core_audio::{Command, HOT_CUES, NUM_DECKS};
use library::{Track, TrackId};
use serde::{Deserialize, Serialize};

use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::workers::LoadedTrack;

/// What to do with cue/grid changes when leaving the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeepCues {
    /// Ask every time.
    #[default]
    Ask,
    /// Always keep them.
    Keep,
    /// Always discard them.
    Discard,
}

struct DeckSnap {
    loaded: Option<LoadedTrack>,
    hot_colors: [eframe::egui::Color32; HOT_CUES],
    saved_cues: Option<(f64, [f64; HOT_CUES])>,
    play_secs: f64,
    recorded: bool,
    auto_gain: Option<(f64, f64)>,
    stem_source: Option<String>,
    /// Library data of the loaded track at the start.
    track: Option<Track>,
}

/// A running sandbox.
pub struct Snapshot {
    decks: Vec<DeckSnap>,
    overloads: u64,
    warned_load: bool,
}

/// A change of cues made in the sandbox.
#[derive(Clone)]
pub struct CueChange {
    deck: usize,
    track: TrackId,
    cue: f64,
    hot: [Option<f64>; HOT_CUES],
}

/// What changed in the sandbox and waits for a decision.
#[derive(Default, Clone)]
pub struct Changes {
    cues: Vec<CueChange>,
    /// Library data from before (grid edits).
    grids: Vec<Track>,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.cues.is_empty() && self.grids.is_empty()
    }
}

/// State of the sandbox.
#[derive(Default)]
pub struct SandboxState {
    /// Running.
    pub on: Option<Snapshot>,
    /// Waiting for the answer "keep the changes?".
    pub ask: Option<Changes>,
}

fn grid_differs(a: &Track, b: &Track) -> bool {
    a.bpm != b.bpm
        || a.grid_offset != b.grid_offset
        || a.grid != b.grid
        || a.grid_locked != b.grid_locked
}

fn cues_differ(t: &Track, cue: f64, hot: &[Option<f64>; HOT_CUES]) -> bool {
    (t.cue_point - cue).abs() > 1e-3
        || t.hot_cue_positions()
            .iter()
            .zip(hot)
            .any(|(a, b)| match (a, b) {
                (Some(a), Some(b)) => (a - b).abs() > 1e-3,
                (None, None) => false,
                _ => true,
            })
}

impl CrateDeckApp {
    /// Is the sandbox on?
    pub fn sandbox_on(&self) -> bool {
        self.sandbox.on.is_some()
    }

    /// Switch the sandbox on or off.
    pub fn toggle_sandbox(&mut self) {
        if self.sandbox_on() {
            self.leave_sandbox();
        } else {
            self.enter_sandbox();
        }
    }

    fn enter_sandbox(&mut self) {
        if self.sandbox.ask.is_some() {
            return;
        }
        let decks = (0..NUM_DECKS)
            .map(|d| {
                let u = &self.decks[d];
                DeckSnap {
                    loaded: u.loaded.clone(),
                    hot_colors: self.hot_colors[d],
                    saved_cues: u.saved_cues,
                    play_secs: u.play_secs,
                    recorded: u.recorded,
                    auto_gain: u.auto_gain,
                    stem_source: u.stem_source.clone(),
                    track: u
                        .loaded
                        .as_ref()
                        .and_then(|l| self.library.get(l.id).cloned()),
                }
            })
            .collect();
        self.sandbox.on = Some(Snapshot {
            decks,
            overloads: self.engine.shared.master.overloads.get(),
            warned_load: false,
        });
        self.engine.set_sandbox(true);
        if crate::preview_player::no_headphones(&self.cfg.audio) {
            self.set_status(
                tr("Sandbox ist an, aber ohne Kopfhörer-Ausgang nicht zu hören (Einstellungen → Audio)"),
                true,
            );
        } else {
            self.set_status(tr("SANDBOX – nur im Kopfhörer"), false);
        }
    }

    /// Cues set and grid edits made in the sandbox.
    fn sandbox_changes(&self, snap: &Snapshot) -> Changes {
        let mut c = Changes::default();
        for (d, s) in snap.decks.iter().enumerate() {
            // Cues of the track the sandbox deck has now.
            let st = &self.engine.shared.deck_status[d];
            if let Some(l) = self.decks[d].loaded.as_ref().filter(|l| l.id != 0) {
                if st.track_id.get() == l.id {
                    let cue = st.cue_point.get();
                    let hot: [Option<f64>; HOT_CUES] = std::array::from_fn(|i| {
                        let v = st.hot_cues[i].get();
                        (v >= 0.0).then_some(v)
                    });
                    if self
                        .library
                        .get(l.id)
                        .is_some_and(|t| cues_differ(t, cue, &hot))
                    {
                        c.cues.push(CueChange {
                            deck: d,
                            track: l.id,
                            cue,
                            hot,
                        });
                    }
                }
            }
            if let Some(old) = &s.track {
                if self
                    .library
                    .get(old.id)
                    .is_some_and(|t| grid_differs(old, t))
                {
                    c.grids.push(old.clone());
                }
            }
        }
        c
    }

    /// Put the screen back to what the audience hears.
    fn leave_sandbox(&mut self) {
        let Some(snap) = self.sandbox.on.take() else {
            return;
        };
        let changes = self.sandbox_changes(&snap);
        self.engine.set_sandbox(false);
        for (d, s) in snap.decks.into_iter().enumerate() {
            let u = &mut self.decks[d];
            let other = u.loaded.as_ref().map(|l| l.id) != s.loaded.as_ref().map(|l| l.id);
            // Loads still decoding belong to the sandbox: drop them.
            u.gen += 1;
            u.loading = None;
            if other {
                u.stem_cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                u.stem_progress = None;
            }
            u.loaded = s.loaded;
            u.saved_cues = s.saved_cues;
            u.play_secs = s.play_secs;
            u.recorded = s.recorded;
            u.auto_gain = s.auto_gain;
            u.stem_source = s.stem_source;
            self.hot_colors[d] = s.hot_colors;
        }
        self.set_status(tr("Sandbox beendet – wieder der echte Mix"), false);
        if changes.is_empty() {
            return;
        }
        match self.cfg.sandbox_keep {
            KeepCues::Keep => self.apply_sandbox_changes(changes, true),
            KeepCues::Discard => self.apply_sandbox_changes(changes, false),
            KeepCues::Ask => self.sandbox.ask = Some(changes),
        }
    }

    /// Keep or discard what was changed in the sandbox.
    pub fn apply_sandbox_changes(&mut self, changes: Changes, keep: bool) {
        if !keep {
            for old in changes.grids {
                let o = old;
                let _ = self.library.update(o.id, |t| {
                    t.bpm = o.bpm;
                    t.grid_offset = o.grid_offset;
                    t.grid = o.grid.clone();
                    t.grid_locked = o.grid_locked;
                    t.grid_source = o.grid_source;
                });
            }
            return;
        }
        for c in changes.cues {
            if let Err(e) = self.library.set_cues(c.track, c.cue, c.hot) {
                tracing::warn!("Cues konnten nicht gespeichert werden: {e}");
            }
            // The deck the audience hears gets them too.
            if self.decks[c.deck].loaded.as_ref().map(|l| l.id) == Some(c.track) {
                self.engine.send(Command::SetCues {
                    deck: c.deck,
                    cue_point: c.cue,
                    hot_cues: c.hot,
                });
                self.decks[c.deck].saved_cues = None;
            }
        }
        for old in changes.grids {
            let Some(t) = self.library.get(old.id).cloned() else {
                continue;
            };
            let grid = std::sync::Arc::new(t.beat_grid());
            for d in 0..NUM_DECKS {
                if let Some(l) = self.decks[d].loaded.as_mut().filter(|l| l.id == t.id) {
                    l.bpm = t.bpm;
                    l.grid_offset = t.grid_offset;
                    l.grid = grid.clone();
                    self.engine.send(Command::SetBeatgrid {
                        deck: d,
                        track_id: t.id,
                        grid: grid.clone(),
                    });
                }
            }
        }
    }

    /// Per frame: warn once if the doubled work causes dropouts.
    pub fn sandbox_tick(&mut self) {
        let overloads = self.engine.shared.master.overloads.get();
        let Some(s) = self.sandbox.on.as_mut() else {
            return;
        };
        if !s.warned_load && overloads > s.overloads + 2 {
            s.warned_load = true;
            self.set_status(
                tr("Die Sandbox überlastet den Rechner – Puffergröße erhöhen oder Sandbox beenden"),
                true,
            );
        }
    }

    /// The audio stream is rebuilt: the sandbox ends without a trace.
    pub fn drop_sandbox(&mut self) {
        if self.sandbox_on() {
            self.leave_sandbox();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_changes_count() {
        let mut t = Track {
            bpm: 120.0,
            ..Default::default()
        };
        t.cue_point = 1.0;
        let mut hot = [None; HOT_CUES];
        assert!(!cues_differ(&t, 1.0, &hot));
        assert!(cues_differ(&t, 2.0, &hot));
        hot[3] = Some(4.0);
        assert!(cues_differ(&t, 1.0, &hot));
        let mut u = t.clone();
        assert!(!grid_differs(&t, &u));
        u.grid_offset = 0.01;
        assert!(grid_differs(&t, &u));
    }
}
