//! Mix Point Link: the mix-out of the playing deck is linked with the
//! mix-in of a track on another deck. When the playing deck reaches the
//! bar of its mix-out, the other deck starts on its mix-in – on the beat
//! and synced. Unlike Automix nothing is faded: fader and EQ stay with the
//! DJ (optionally the transition can run like in Automix).
//!
//! The start itself is an armed [`Command::StartAtBeat`] in the engine, so
//! it is sample-accurate and independent of the GUI frame rate.

use analysis::grid::BeatGrid;
use core_audio::automix::AutoPlan;
use core_audio::Command;

use crate::app::CrateDeckApp;
use crate::automix::{engine_beat, engine_time, fit_length, next_bar, tempo_matchable};
use crate::i18n::tr;
use crate::shortcuts::deck_letter;

/// A running link.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixLink {
    /// Playing deck (its mix-out).
    pub from: usize,
    /// Deck that starts (on its mix-in).
    pub to: usize,
    /// Beat of `from` on which `to` starts (a bar start).
    pub out_beat: f64,
    /// Mix-in of the track on `to` (seconds).
    pub in_time: f64,
    /// Automix transition plan sent with it (if "like Automix").
    pub plan_id: Option<u32>,
    /// Made outside the sandbox: it runs on the real master and goes on
    /// while the sandbox is on. A link made in the sandbox only exists there.
    pub master: bool,
    /// The engine reported the start as armed at least once.
    armed_seen: bool,
    /// GUI frames since the link was made (the engine needs a callback).
    age: u32,
}

/// Where a link starts: the bar of the mix-out (or the next bar when the
/// mix-out is already behind), and the mix-in on a beat of the other track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkPlan {
    /// Beat of the playing deck (multiple of 4).
    pub out_beat: f64,
    /// Mix-in in seconds, on a beat.
    pub in_time: f64,
}

/// Plan a link from the mix-out of a playing track (at `pos` seconds) to
/// the mix-in of another track.
pub fn plan_link(
    out_grid: &BeatGrid,
    mix_out: f64,
    pos: f64,
    in_grid: &BeatGrid,
    mix_in: f64,
) -> LinkPlan {
    let now = engine_beat(out_grid, pos);
    let mut out_beat = (engine_beat(out_grid, mix_out) / 4.0).round() * 4.0;
    if out_beat < now + 0.5 {
        out_beat = next_bar(now);
    }
    LinkPlan {
        out_beat,
        in_time: crate::automix::snap_to_beat(mix_in, in_grid),
    }
}

impl CrateDeckApp {
    /// Other deck a link from `from` goes to: the partner deck (A↔B, C↔D)
    /// if it has a stopped track, else any other deck with a stopped track.
    pub fn link_target(&self, from: usize) -> Option<usize> {
        let ok = |d: usize| {
            d != from
                && d < self.cfg.decks()
                && self.decks[d].loaded.is_some()
                && !self.engine.shared.deck_status[d].playing.get()
        };
        let partner = from ^ 1;
        if ok(partner) {
            return Some(partner);
        }
        (0..self.cfg.decks()).find(|&d| ok(d))
    }

    /// Link the mix-out of `from` with the mix-in of `to` (or the deck from
    /// [`Self::link_target`]). Returns a message for the status line.
    pub fn link_mix_points(&mut self, from: usize, to: Option<usize>) -> Result<String, String> {
        if self.automix.state != crate::automix::RunState::Off {
            return Err(tr("Mix Point Link geht nicht, solange Automix läuft").into());
        }
        if self.sandbox_on() && self.mix_link.is_some_and(|l| l.master) {
            return Err(tr(
                "Ein Link auf dem echten Master läuft noch – erst aufheben, dann in der Sandbox neu setzen",
            )
            .into());
        }
        let sh = self.engine.shared.clone();
        let Some(out_info) = self.decks[from].loaded.clone() else {
            return Err(tr("Link: Auf dem Deck ist kein Track geladen").into());
        };
        if !sh.deck_status[from].playing.get() {
            return Err(tr("Link: Das Deck mit dem Mix-Out muss laufen").into());
        }
        let to = to
            .or_else(|| self.link_target(from))
            .ok_or_else(|| tr("Link: Kein anderes Deck mit einem gestoppten Track").to_string())?;
        if to == from || self.decks[to].loaded.is_none() {
            return Err(tr("Link: Auf dem anderen Deck ist kein Track geladen").into());
        }
        if sh.deck_status[to].playing.get() {
            return Err(tr("Link: Das andere Deck läuft schon").into());
        }
        let in_info = self.decks[to].loaded.clone().unwrap_or(out_info.clone());
        let beats = self.cfg.automix.beats;
        let (_, mix_out) = self
            .library
            .get(out_info.id)
            .map(|t| t.mix_points(beats))
            .unwrap_or((0.0, (out_info.duration - 30.0).max(0.0)));
        let (mix_in, _) = self
            .library
            .get(in_info.id)
            .map(|t| t.mix_points(beats))
            .unwrap_or((0.0, 0.0));
        let pos = sh.deck_status[from].position.get();
        let plan = plan_link(&out_info.grid, mix_out, pos, &in_info.grid, mix_in);
        // Synced start: the pitch fader of the other deck must reach the tempo.
        let tempo = sh.deck_status[from].tempo.get().max(0.01);
        let out_local = out_info
            .grid
            .bpm_at(engine_time(&out_info.grid, plan.out_beat));
        let in_local = in_info.grid.bpm_at(plan.in_time);
        if out_local > 1.0 && in_local > 1.0 {
            let need = (out_local * tempo / in_local - 1.0).abs() as f32;
            let p = &sh.decks[to];
            if need > p.pitch_range.get() * 0.95 {
                p.pitch_range.set(if need < 0.15 { 0.16 } else { 0.5 });
            }
        }
        self.unlink_quietly();
        self.engine.send(Command::Seek {
            deck: to,
            seconds: plan.in_time,
        });
        self.engine.send(Command::StartAtBeat {
            deck: to,
            reference: from,
            beat: plan.out_beat,
            sync: true,
        });
        // Optional: the transition like Automix (faders/EQ automated).
        let plan_id = if self.cfg.link_transition {
            let cfg = &self.cfg.automix;
            let og = &out_info.grid;
            let end = self
                .library
                .get(out_info.id)
                .and_then(|t| t.audible.map(|a| a.1))
                .unwrap_or(out_info.duration);
            let room = engine_beat(og, end) - plan.out_beat;
            let sync = tempo_matchable(out_local * tempo, in_local, cfg.tempo_limit);
            let id = self.automix.next_plan_id();
            let kind = cfg.transition();
            let length = fit_length(cfg.beats, room);
            let echo = cfg.echo_out.then_some(0);
            let ret = if sync && cfg.tempo_return {
                cfg.return_bars as f64 * 4.0
            } else {
                0.0
            };
            self.engine.send(Command::AutoPlan(AutoPlan {
                id,
                outgoing: from,
                incoming: to,
                start_beat: engine_beat(&in_info.grid, plan.in_time),
                beats: length,
                kind,
                sync,
                tempo_return_beats: ret,
                echo_unit: echo,
            }));
            Some(id)
        } else {
            None
        };
        self.mix_link = Some(MixLink {
            from,
            to,
            out_beat: plan.out_beat,
            in_time: plan.in_time,
            plan_id,
            master: !self.sandbox_on(),
            armed_seen: false,
            age: 0,
        });
        Ok(tf!(
            "Link: Deck {} startet am Mix-Out von Deck {} (Takt {})",
            "Link: deck {} starts at the mix-out of deck {} (bar {})",
            deck_letter(to),
            deck_letter(from),
            (plan.out_beat / 4.0) as i64 + 1
        ))
    }

    /// Cancel the link (the other deck does not start).
    pub fn unlink(&mut self) -> Option<String> {
        let l = self.mix_link?;
        self.unlink_quietly();
        Some(tf!(
            "Link Deck {} → {} aufgehoben",
            "Link deck {} → {} cancelled",
            deck_letter(l.from),
            deck_letter(l.to)
        ))
    }

    fn unlink_quietly(&mut self) {
        if let Some(l) = self.mix_link.take() {
            // A sandbox link has nothing left to cancel once the sandbox is gone.
            if !l.master && !self.sandbox_on() {
                return;
            }
            let sh = self.link_sh(&l);
            if !sh.deck_status[l.to].playing.get() {
                self.link_send(&l, Command::Disarm(l.to));
                if l.plan_id.is_some_and(|id| id == sh.automix.plan_id.get()) {
                    self.link_send(&l, Command::AutoCancel);
                }
            }
        }
    }

    /// The parameter/status block a link runs on.
    fn link_sh(&self, l: &MixLink) -> std::sync::Arc<core_audio::Shared> {
        if l.master {
            self.master_sh()
        } else {
            self.engine.shared.clone()
        }
    }

    /// Send a command to where the link runs.
    fn link_send(&self, l: &MixLink, cmd: Command) {
        if l.master {
            self.send_master(cmd);
        } else {
            self.engine.send(cmd);
        }
    }

    /// Link or unlink from deck `d` (button, MIDI, keyboard).
    pub fn toggle_link(&mut self, d: usize) {
        let involved = self.mix_link.is_some_and(|l| l.from == d || l.to == d);
        let msg = if involved {
            self.unlink().map(Ok)
        } else {
            Some(self.link_mix_points(d, None))
        };
        match msg {
            Some(Ok(m)) => self.set_status(m, false),
            Some(Err(e)) => self.set_status(e, true),
            None => {}
        }
    }

    /// Beats until the linked deck starts (for the countdown).
    pub fn link_beats_left(&self) -> Option<f64> {
        let l = self.mix_link?;
        if l.master && self.sandbox_on() {
            // The screen shows the sandbox: count on the real master deck.
            let info = self.master_loaded(l.from)?;
            let pos = self.master_sh().deck_status[l.from].position.get();
            return Some((l.out_beat - engine_beat(&info.grid, pos)).max(0.0));
        }
        let info = self.decks[l.from].loaded.as_ref()?;
        let now = engine_beat(&info.grid, self.decks[l.from].disp_pos);
        Some((l.out_beat - now).max(0.0))
    }

    /// Per frame: the link ends when the deck started or the start was
    /// cancelled (play/cue/load on the deck, the playing deck stopped).
    pub fn mix_link_tick(&mut self) {
        let Some(mut l) = self.mix_link else { return };
        if !l.master && !self.sandbox_on() {
            self.mix_link = None;
            return;
        }
        let sh = self.link_sh(&l);
        let st = &sh.deck_status;
        l.age = l.age.saturating_add(1);
        let armed = st[l.to].armed.get();
        if armed {
            l.armed_seen = true;
        }
        if st[l.to].playing.get() && !armed {
            self.mix_link = None;
            self.set_status(
                tf!(
                    "Link: Deck {} läuft",
                    "Link: deck {} is playing",
                    deck_letter(l.to)
                ),
                false,
            );
            return;
        }
        let stale = l.age > 30 && !armed;
        if (l.armed_seen && !armed) || stale || !st[l.from].playing.get() {
            self.unlink_quietly();
            self.set_status(tr("Link aufgehoben"), false);
            return;
        }
        self.mix_link = Some(l);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_starts_on_the_bar_of_the_mix_out() {
        let g = BeatGrid::constant(120.0, 0.0);
        // Mix-out at 100.2 s = beat 200.4 → bar at beat 200.
        let p = plan_link(&g, 100.2, 30.0, &g, 16.1);
        assert_eq!(p.out_beat, 200.0);
        assert!((p.in_time - 16.0).abs() < 1e-9, "mix-in on a beat");
        // Mix-out already behind: the next bar from now.
        let p = plan_link(&g, 20.0, 31.3, &g, 0.0);
        assert_eq!(p.out_beat, 64.0);
        // A variable grid counts its own beats.
        let v = BeatGrid::constant(120.0, 0.0)
            .with_marker_at(16.0)
            .with_bpm_at(130.0, 17.0);
        let p = plan_link(&v, 40.0, 0.0, &g, 0.0);
        let beat = v.beat_at(40.0);
        assert_eq!(p.out_beat, (beat / 4.0).round() * 4.0);
    }
}
