//! Automix: plays a queue of tracks on two decks and mixes them in time.
//!
//! The logic runs on the GUI thread (once per frame) and only decides *what*
//! happens: it loads the next track early, puts it on its mix-in and sends
//! the engine a [`Command::StartAtBeat`] plus an [`AutoPlan`]. The engine
//! starts the track sample-accurately on the bar and runs the transition on
//! the beat, so nothing depends on the frame rate of the interface.
//!
//! When the DJ moves a fader, EQ, filter or the crossfader of an Automix
//! deck, or presses play/cue there, Automix pauses at once instead of
//! working against them.

use std::time::{Duration, Instant};

use core_audio::automix::{phase, AutoPlan, TransitionKind};
use core_audio::params::{Shared, XfaderAssign};
use core_audio::Command;
use eframe::egui;
use library::{Track, TrackId};
use serde::{Deserialize, Serialize};

use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// What happens when the queue is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EndMode {
    /// Let the last track play out, then stop.
    #[default]
    Stop,
    /// Play the list again.
    Repeat,
    /// Add matching tracks from the library (tempo ±4 %, harmonic, not
    /// played in the last hour).
    Fill,
}

impl EndMode {
    /// All modes in display order.
    pub const ALL: [EndMode; 3] = [EndMode::Stop, EndMode::Repeat, EndMode::Fill];

    /// Label for the interface.
    pub fn label(self) -> &'static str {
        match self {
            EndMode::Stop => tr("Stoppen"),
            EndMode::Repeat => tr("Liste wiederholen"),
            EndMode::Fill => tr("Passende Tracks anhängen"),
        }
    }
}

/// Label of a transition kind.
pub fn kind_label(k: TransitionKind) -> &'static str {
    match k {
        TransitionKind::Crossfade => tr("Crossfade"),
        TransitionKind::EqSwap => tr("EQ-Wechsel"),
        TransitionKind::Filter => tr("Filter"),
    }
}

/// Automix settings (saved in the config).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomixConfig {
    /// Transition kind ([`TransitionKind`] as integer).
    pub kind: u32,
    /// Transition length in beats (8, 16, 32, 64).
    pub beats: u32,
    /// Bring the tempo back to the original of the new track afterwards.
    pub tempo_return: bool,
    /// Bars for the tempo return.
    pub return_bars: u32,
    /// Largest tempo difference (percent) that is still beat-matched.
    pub tempo_limit: f32,
    /// Echo-out at the end of the old track (FX unit 1).
    pub echo_out: bool,
    /// What happens when the list is empty.
    pub end_mode: EndMode,
    /// With four decks: use C/D (A/B stay free).
    pub use_cd: bool,
    /// Load the next track this many seconds before the transition.
    pub preload_secs: f64,
}

impl Default for AutomixConfig {
    fn default() -> Self {
        Self {
            kind: TransitionKind::EqSwap as u32,
            beats: library::DEFAULT_MIX_BEATS,
            tempo_return: true,
            return_bars: 4,
            tempo_limit: 8.0,
            echo_out: false,
            end_mode: EndMode::Stop,
            use_cd: false,
            preload_secs: 30.0,
        }
    }
}

impl AutomixConfig {
    /// The transition kind.
    pub fn transition(&self) -> TransitionKind {
        TransitionKind::from_u32(self.kind)
    }
}

/// Lengths offered in the interface.
pub const LENGTHS: [u32; 4] = [8, 16, 32, 64];

/// Running state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunState {
    /// Not active.
    #[default]
    Off,
    /// Mixing.
    Running,
    /// Paused by the user (or by an intervention).
    Paused,
}

/// Preparation of the next track.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// Loading / waiting for the analysis.
    Loading,
    /// Start and transition are with the engine.
    Armed {
        plan_id: u32,
        /// Mix-out time in the outgoing track (seconds).
        out_time: f64,
    },
}

/// The track that comes next.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Next {
    deck: usize,
    id: TrackId,
    stage: Stage,
    from_queue: bool,
}

/// Values the user can change on the Automix decks: fader, three EQ bands,
/// three kills and the filter per deck, plus the crossfader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot([f32; 17]);

impl Snapshot {
    /// Read the controls of the deck pair.
    pub fn take(sh: &Shared, pair: [usize; 2]) -> Self {
        let mut v = [0.0f32; 17];
        for (k, &d) in pair.iter().enumerate() {
            let p = &sh.decks[d];
            let o = k * 8;
            v[o] = p.fader.get();
            for b in 0..3 {
                v[o + 1 + b] = p.eq[b].get();
                v[o + 4 + b] = if p.kill[b].get() { 1.0 } else { 0.0 };
            }
            v[o + 7] = p.filter.get();
        }
        v[16] = sh.mixer.crossfader.get();
        Self(v)
    }

    /// Did the user move something between `self` and `now`?
    pub fn touched(&self, now: &Snapshot) -> bool {
        self.0
            .iter()
            .zip(now.0.iter())
            .any(|(a, b)| (a - b).abs() > 0.002)
    }
}

/// Automix state (GUI thread).
#[derive(Debug, Default)]
pub struct Automix {
    /// Tracks to play, in order.
    pub queue: Vec<TrackId>,
    /// Running state.
    pub state: RunState,
    /// The Automix list is shown in the library.
    pub show: bool,
    /// Deck that plays the current track.
    pub current: Option<usize>,
    next: Option<Next>,
    /// Tracks played in this session (for "repeat").
    pub played: Vec<TrackId>,
    /// Tracks skipped with "choose next again" (not suggested again).
    rejected: Vec<TrackId>,
    watch: Option<Snapshot>,
    skip: bool,
    plan_seq: u32,
    /// Why Automix paused (shown in the header).
    pub pause_reason: Option<String>,
    /// Crossfader assignments before Automix set its decks to "thru".
    saved_assign: Vec<(usize, u32)>,
    /// No transport checks until then (Automix itself just acted).
    quiet_until: Option<Instant>,
    /// The queue changed and should be saved.
    pub dirty: bool,
    /// The load Automix asked for last: (deck, track, for the real master
    /// during the sandbox). Asked again when the sandbox switches meanwhile.
    load_issued: Option<(usize, TrackId, bool)>,
}

/// `t` moved to the nearest beat of the grid (unchanged without a tempo).
pub fn snap_to_beat(t: f64, grid: &analysis::grid::BeatGrid) -> f64 {
    if grid.is_empty() {
        return t;
    }
    grid.nearest_beat_time(t).max(0.0)
}

/// Beat index at `t` as the engine counts it (120 BPM from 0 s without a grid).
pub fn engine_beat(g: &analysis::grid::BeatGrid, t: f64) -> f64 {
    if g.is_empty() {
        t * 2.0
    } else {
        g.beat_at(t)
    }
}

/// Time of a beat index as the engine counts it.
pub fn engine_time(g: &analysis::grid::BeatGrid, beat: f64) -> f64 {
    if g.is_empty() {
        beat / 2.0
    } else {
        g.time_at(beat)
    }
}

/// Beat index of the next bar start after `beat` (at least half a beat ahead).
pub fn next_bar(beat: f64) -> f64 {
    ((beat + 0.5) / 4.0).ceil() * 4.0
}

/// The longest of 4/8/16/32/64 beats that fits `room` beats and `wanted`.
pub fn fit_length(wanted: u32, room: f64) -> f64 {
    let limit = (wanted as f64).min(room);
    [64.0, 32.0, 16.0, 8.0, 4.0]
        .into_iter()
        .find(|&b| b <= limit)
        .unwrap_or(4.0)
}

/// Can `incoming` (BPM) be beat-matched to `outgoing` (effective BPM)?
pub fn tempo_matchable(outgoing: f64, incoming: f64, limit_percent: f32) -> bool {
    outgoing > 0.0
        && incoming > 0.0
        && ((incoming / outgoing) - 1.0).abs() * 100.0 <= limit_percent as f64
}

/// Best library track after `reference` for "add matching tracks": tempo
/// within ±4 %, harmonically compatible, not played in the last hour and
/// not in `exclude`.
pub fn choose_fill(
    tracks: &[Track],
    reference: &Track,
    exclude: &[TrackId],
    now_unix: u64,
) -> Option<TrackId> {
    let key = analysis::MusicalKey::parse(&reference.key);
    tracks
        .iter()
        .filter(|t| t.id != reference.id && !exclude.contains(&t.id))
        .filter(|t| {
            t.last_played
                .is_none_or(|p| now_unix.saturating_sub(p) > 3600)
        })
        .filter_map(|t| {
            crate::mcp_tools::match_score(key, reference.bpm, t, 4.0).map(|(s, _, _)| (s, t.id))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Automix {
    /// A new transition plan id (also used by Mix Point Link).
    pub fn next_plan_id(&mut self) -> u32 {
        self.plan_seq = self.plan_seq.wrapping_add(1).max(1);
        self.plan_seq
    }

    /// The two decks Automix uses.
    pub fn pair(cfg: &crate::config::AppConfig) -> [usize; 2] {
        if cfg.decks() == 4 && cfg.automix.use_cd {
            [2, 3]
        } else {
            [0, 1]
        }
    }

    /// The deck of the pair that is not `d`.
    fn other(pair: [usize; 2], d: usize) -> usize {
        if pair[0] == d {
            pair[1]
        } else {
            pair[0]
        }
    }

    /// Id of the next track (if one is chosen).
    pub fn next_track(&self) -> Option<(usize, TrackId)> {
        self.next.map(|n| (n.deck, n.id))
    }

    /// Is the start and transition handed to the engine?
    pub fn armed(&self) -> bool {
        matches!(
            self.next,
            Some(Next {
                stage: Stage::Armed { .. },
                ..
            })
        )
    }

    /// Mix-out time of the running track (seconds in the track), once known.
    pub fn transition_at(&self) -> Option<f64> {
        match self.next {
            Some(Next {
                stage: Stage::Armed { out_time, .. },
                ..
            }) => Some(out_time),
            _ => None,
        }
    }

    fn quiet(&mut self, ms: u64) {
        self.quiet_until = Some(Instant::now() + Duration::from_millis(ms));
        self.watch = None;
    }

    fn is_quiet(&self) -> bool {
        self.quiet_until.is_some_and(|t| Instant::now() < t)
    }

    /// Check whether the user took over: a control moved on the pair or the
    /// transport changed against the plan. `waiting`: the next deck should
    /// still be silent.
    pub fn intervention(&mut self, sh: &Shared, pair: [usize; 2]) -> Option<String> {
        let snap = Snapshot::take(sh, pair);
        let prev = self.watch.replace(snap);
        if self.is_quiet() {
            return None;
        }
        if prev.is_some_and(|p| p.touched(&snap)) {
            return Some(tr("Regler bewegt").to_string());
        }
        if let Some(cur) = self.current {
            let st = &sh.deck_status[cur];
            let at_end = st.position.get() >= st.duration.get() - 0.5;
            let handing_over = self.next.is_some_and(|n| {
                matches!(n.stage, Stage::Armed { .. }) && sh.deck_status[n.deck].playing.get()
            });
            if !st.playing.get() && !at_end && !handing_over {
                return Some(tr("Deck gestoppt").to_string());
            }
        }
        if let Some(n) = self.next {
            let st = &sh.automix;
            let waiting = match n.stage {
                Stage::Loading => true,
                Stage::Armed { plan_id, .. } => {
                    st.plan_id.get() == plan_id && st.phase.get() == phase::WAITING
                }
            };
            if waiting && sh.deck_status[n.deck].playing.get() {
                return Some(tr("Deck gestartet").to_string());
            }
        }
        None
    }
}

impl CrateDeckApp {
    /// Settings changed: the library keeps its stored mix points in step.
    pub fn automix_apply_settings(&mut self) {
        self.library.mix_beats = self.cfg.automix.beats;
    }

    /// Add tracks (only ids from the library) at the end or as next.
    pub fn automix_add(&mut self, ids: &[TrackId], as_next: bool) -> usize {
        let ids: Vec<TrackId> = ids
            .iter()
            .copied()
            .filter(|id| self.library.get(*id).is_some())
            .collect();
        let n = ids.len();
        if as_next {
            for (k, id) in ids.into_iter().enumerate() {
                self.automix.queue.insert(k, id);
            }
        } else {
            self.automix.queue.extend(ids);
        }
        self.automix.dirty = true;
        n
    }

    /// Start or resume.
    pub fn automix_start(&mut self) {
        let sh = self.master_sh();
        let pair = Automix::pair(&self.cfg);
        let playing: Vec<usize> = pair
            .into_iter()
            .filter(|&d| sh.deck_status[d].playing.get() && self.master_loaded(d).is_some())
            .collect();
        let a = &mut self.automix;
        if a.queue.is_empty() && playing.is_empty() && a.next.is_none() {
            self.set_status(tr("Automix: die Liste ist leer"), true);
            return;
        }
        a.state = RunState::Running;
        a.pause_reason = None;
        a.skip = false;
        // Take over what plays now (both playing: the one with more left).
        let left = |d: usize| sh.deck_status[d].duration.get() - sh.deck_status[d].position.get();
        a.current = playing
            .iter()
            .copied()
            .max_by(|&x, &y| left(x).total_cmp(&left(y)));
        for d in pair {
            let p = &sh.decks[d];
            if !a.saved_assign.iter().any(|(x, _)| *x == d) {
                a.saved_assign.push((d, p.xfader_assign.get()));
            }
            p.xfader_assign.set(XfaderAssign::Thru as u32);
            p.keylock.set(true);
        }
        a.quiet(400);
        self.set_status(tr("Automix läuft"), false);
    }

    /// Pause (the engine keeps the current sound, the DJ takes over).
    pub fn automix_pause(&mut self, reason: Option<String>) {
        if self.automix.state != RunState::Running {
            return;
        }
        self.send_master(Command::AutoCancel);
        let sh = self.master_sh();
        let a = &mut self.automix;
        a.state = RunState::Paused;
        // A next track that is not audible yet goes back into the queue.
        if let Some(n) = a.next.take() {
            if sh.deck_status[n.deck].playing.get() {
                // The transition was running: the new track is current now.
                a.current = Some(n.deck);
                a.played.push(n.id);
            } else if n.from_queue {
                a.queue.insert(0, n.id);
                a.dirty = true;
            }
        }
        let msg = match &reason {
            Some(r) => tf!(
                "Automix pausiert ({}) – übernehmen?",
                "Automix paused ({}) – take over?",
                r
            ),
            None => tr("Automix pausiert").to_string(),
        };
        a.pause_reason = reason;
        self.set_status(msg, false);
    }

    /// End Automix (decks keep playing).
    pub fn automix_stop(&mut self) {
        if self.automix.state == RunState::Running {
            self.automix_pause(None);
        }
        let sh = self.master_sh();
        let a = &mut self.automix;
        a.state = RunState::Off;
        a.pause_reason = None;
        a.current = None;
        for (d, v) in a.saved_assign.drain(..) {
            sh.decks[d].xfader_assign.set(v);
        }
        self.set_status(tr("Automix beendet"), false);
    }

    /// Start / pause / resume (one button or key).
    pub fn automix_toggle(&mut self) {
        match self.automix.state {
            RunState::Running => self.automix_pause(None),
            RunState::Off | RunState::Paused => self.automix_start(),
        }
    }

    /// Mix into the next track from the next bar.
    pub fn automix_skip(&mut self) -> Result<(), String> {
        if self.automix.state != RunState::Running {
            return Err(tr("Automix läuft nicht").to_string());
        }
        let msh = self.master_sh();
        let sh = &msh.automix;
        if let Some(n) = self.automix.next {
            if let Stage::Armed { plan_id, .. } = n.stage {
                if sh.plan_id.get() == plan_id && sh.phase.get() != phase::WAITING {
                    return Err(tr("Der Übergang läuft bereits").to_string());
                }
                // Re-plan from the next bar.
                self.send_master(Command::AutoCancel);
                self.automix.next = Some(Next {
                    stage: Stage::Loading,
                    ..n
                });
            }
        }
        self.automix.skip = true;
        self.automix.quiet(300);
        Ok(())
    }

    /// Choose the next track again (the chosen one goes to the end).
    pub fn automix_reselect(&mut self) -> Result<(), String> {
        let Some(n) = self.automix.next else {
            return Err(tr("Noch kein nächster Track gewählt").to_string());
        };
        let sh = self.master_sh();
        if sh.deck_status[n.deck].playing.get() {
            return Err(tr("Der Übergang läuft bereits").to_string());
        }
        self.send_master(Command::AutoCancel);
        let a = &mut self.automix;
        a.next = None;
        if n.from_queue {
            a.queue.push(n.id);
            a.dirty = true;
        }
        a.rejected.push(n.id);
        a.quiet(300);
        Ok(())
    }

    /// Next track id: the queue first, then the end mode.
    fn automix_pick(&mut self, current: Option<TrackId>) -> Option<(TrackId, bool)> {
        let a = &mut self.automix;
        // Skip ids that left the library; avoid an immediate repeat.
        while !a.queue.is_empty() {
            let id = a.queue.remove(0);
            a.dirty = true;
            if self.library.get(id).is_some() {
                if Some(id) == current && !a.queue.is_empty() {
                    a.queue.push(id);
                    continue;
                }
                return Some((id, true));
            }
        }
        match self.cfg.automix.end_mode {
            EndMode::Stop => None,
            EndMode::Repeat => {
                if a.played.is_empty() {
                    return None;
                }
                a.queue = std::mem::take(&mut a.played);
                if a.queue.len() > 1 && a.queue.first().copied() == current {
                    a.queue.rotate_left(1);
                }
                a.dirty = true;
                let id = a.queue.remove(0);
                Some((id, true))
            }
            EndMode::Fill => {
                let reference = self.library.get(current?)?;
                let mut exclude = a.played.clone();
                exclude.extend(a.rejected.iter().copied());
                choose_fill(self.library.tracks(), reference, &exclude, unix_now())
                    .map(|id| (id, false))
            }
        }
    }

    /// Is `id` on deck `d`, decoded, sent to the engine and analysed?
    fn automix_ready(&self, d: usize, id: TrackId) -> bool {
        self.master_loaded(d).is_some_and(|l| l.id == id)
            && self.master_sh().deck_status[d].track_id.get() == id
            && self.library.get(id).is_some_and(|t| t.analyzed)
    }

    /// Load a track for Automix onto the real master's deck.
    fn automix_load(&mut self, deck: usize, id: TrackId, ctx: &egui::Context) {
        self.automix.load_issued = Some((deck, id, self.sandbox_on()));
        self.load_track_master(deck, id, ctx);
    }

    /// A load that was started before the sandbox switched (or is gone) is
    /// asked again for the right place.
    fn automix_reload_if_lost(&mut self, n: Next, ctx: &egui::Context) {
        let now = (n.deck, n.id, self.sandbox_on());
        if self.automix.load_issued != Some(now)
            && self.master_loaded(n.deck).is_none_or(|l| l.id != n.id)
        {
            self.automix_load(n.deck, n.id, ctx);
        }
    }

    /// The track for the next transition cannot be loaded: choose another.
    pub fn automix_load_failed(&mut self) {
        self.automix.load_issued = None;
        if let Some(n) = self.automix.next {
            if n.stage == Stage::Loading {
                self.automix.next = None;
            }
        }
    }

    /// Neutral channel for an Automix deck that is not playing.
    fn automix_prepare(&mut self, d: usize, id: TrackId) {
        let sh = self.master_sh();
        let p = &sh.decks[d];
        p.fader.set(1.0);
        for b in 0..3 {
            p.eq[b].set(1.0);
            p.kill[b].set(false);
        }
        p.filter.set(0.0);
        p.reset_auto();
        p.keylock.set(true);
        p.pitch.set(0.0);
        p.xfader_assign.set(XfaderAssign::Thru as u32);
        // Auto-Gain always (Automix levels the tracks).
        if let Some(lufs) = self.library.get(id).and_then(|t| t.loudness) {
            let db = analysis::loudness::auto_gain_db(lufs, self.cfg.auto_gain_target as f64);
            p.gain.set(core_audio::dsp::db_to_gain(db as f32));
            self.master_set_auto_gain(d, Some((db, lufs)));
        }
        self.automix.quiet(400);
    }

    /// Called once per frame.
    pub fn automix_tick(&mut self, ctx: &egui::Context) {
        // In the sandbox the screen shows the copy; Automix keeps working on
        // the real master (commands via `send_master`, state from the master
        // block, track info of the real decks).
        if self.automix.dirty && !self.demo_mode {
            self.automix.dirty = false;
            let _ = self
                .library
                .set_setting(library::dupes::AUTOMIX_QUEUE, &self.automix.queue);
        }
        if self.automix.state != RunState::Running {
            return;
        }
        let sh = self.master_sh();
        let pair = Automix::pair(&self.cfg);
        // 1. A finished transition: hand over to the new deck.
        if let (Some(cur), Some(n)) = (self.automix.current, self.automix.next) {
            if let Stage::Armed { plan_id, .. } = n.stage {
                let st = &sh.automix;
                let ph = st.phase.get();
                let over = st.plan_id.get() == plan_id
                    && matches!(ph, phase::TEMPO_RETURN | phase::DONE)
                    && sh.deck_status[n.deck].playing.get()
                    && !sh.deck_status[cur].playing.get();
                if over {
                    tracing::info!(
                        "Automix: Übergang {} → {} fertig",
                        crate::shortcuts::deck_letter(cur),
                        crate::shortcuts::deck_letter(n.deck)
                    );
                    self.send_master(Command::Eject(cur));
                    self.master_set_loaded(cur, None);
                    let a = &mut self.automix;
                    a.current = Some(n.deck);
                    a.next = None;
                    a.played.push(n.id);
                    a.quiet(300);
                    return;
                }
            }
        }
        // 2. The DJ took over?
        if let Some(reason) = self.automix.intervention(&sh, pair) {
            self.automix_pause(Some(reason));
            return;
        }
        match self.automix.current {
            None => self.automix_begin(pair, ctx),
            Some(cur) => self.automix_follow(cur, pair, ctx),
        }
    }

    /// Nothing plays: start the first track (no transition).
    fn automix_begin(&mut self, pair: [usize; 2], ctx: &egui::Context) {
        let sh = self.master_sh();
        if self.automix.next.is_none() {
            let Some((id, from_queue)) = self.automix_pick(None) else {
                self.automix_stop();
                self.set_status(tr("Automix: Liste zu Ende"), false);
                return;
            };
            let deck = pair
                .into_iter()
                .find(|&d| !sh.deck_status[d].playing.get())
                .unwrap_or(pair[0]);
            self.automix.next = Some(Next {
                deck,
                id,
                stage: Stage::Loading,
                from_queue,
            });
            if !self.master_loaded(deck).is_some_and(|l| l.id == id) {
                self.automix_load(deck, id, ctx);
            }
            return;
        }
        let Some(n) = self.automix.next else { return };
        if !self.automix_ready(n.deck, n.id) {
            self.automix_reload_if_lost(n, ctx);
            return;
        }
        let beats = self.cfg.automix.beats;
        let (mix_in, _) = self
            .library
            .get(n.id)
            .map(|t| t.mix_points(beats))
            .unwrap_or((0.0, 0.0));
        self.automix_prepare(n.deck, n.id);
        self.send_master(Command::Seek {
            deck: n.deck,
            seconds: mix_in,
        });
        self.send_master(Command::Play(n.deck));
        let a = &mut self.automix;
        a.current = Some(n.deck);
        a.next = None;
        a.played.push(n.id);
        a.quiet(600);
    }

    /// A track plays: load the next one early and arm the transition.
    fn automix_follow(&mut self, cur: usize, pair: [usize; 2], ctx: &egui::Context) {
        let sh = self.master_sh();
        let st = &sh.deck_status[cur];
        let Some(cur_info) = self.master_loaded(cur).cloned() else {
            self.automix.current = None;
            return;
        };
        // Ran out without a transition (nothing queued in time).
        if !st.playing.get() {
            self.automix.current = None;
            if self.automix.next.is_none()
                && self.cfg.automix.end_mode == EndMode::Stop
                && self.automix.queue.is_empty()
            {
                self.automix_stop();
                self.set_status(tr("Automix: Liste zu Ende"), false);
            }
            return;
        }
        let beats = self.cfg.automix.beats;
        let cur_track = self.library.get(cur_info.id).cloned();
        let (_, mix_out) = cur_track
            .as_ref()
            .map(|t| t.mix_points(beats))
            .unwrap_or((0.0, (cur_info.duration - 30.0).max(0.0)));
        let pos = st.position.get();
        let tempo = st.tempo.get().max(0.01);
        let remaining = (mix_out - pos) / tempo;
        let other = Automix::other(pair, cur);
        if self.automix.next.is_none() {
            if remaining > self.cfg.automix.preload_secs && !self.automix.skip {
                return;
            }
            if sh.deck_status[other].playing.get() {
                return;
            }
            let Some((id, from_queue)) = self.automix_pick(Some(cur_info.id)) else {
                return; // list at its end: the track plays out
            };
            self.automix.next = Some(Next {
                deck: other,
                id,
                stage: Stage::Loading,
                from_queue,
            });
            if !self.master_loaded(other).is_some_and(|l| l.id == id) {
                self.automix_load(other, id, ctx);
            }
            return;
        }
        let Some(n) = self.automix.next else { return };
        if n.stage != Stage::Loading {
            return;
        }
        if !self.automix_ready(n.deck, n.id) {
            self.automix_reload_if_lost(n, ctx);
            return;
        }
        let Some(in_info) = self.master_loaded(n.deck).cloned() else {
            return;
        };
        let in_track = self.library.get(n.id).cloned();
        let (mix_in, _) = in_track
            .as_ref()
            .map(|t| t.mix_points(beats))
            .unwrap_or((0.0, 0.0));
        self.automix_prepare(n.deck, n.id);
        // Beat positions on the grids the engine uses (also variable ones).
        let (og, ig) = (&cur_info.grid, &in_info.grid);
        let beat_now = engine_beat(og, pos);
        let mut out_beat = engine_beat(og, mix_out).round();
        if self.automix.skip || out_beat < beat_now + 0.5 {
            out_beat = next_bar(beat_now);
        }
        let end = cur_track
            .as_ref()
            .and_then(|t| t.audible.map(|a| a.1))
            .unwrap_or(cur_info.duration);
        let room = engine_beat(og, end) - out_beat;
        let cfg = &self.cfg.automix;
        // Local tempo of both tracks where they meet.
        let out_local = og.bpm_at(engine_time(og, out_beat));
        let in_local = ig.bpm_at(mix_in);
        let sync = out_local > 1.0
            && in_local > 1.0
            && tempo_matchable(out_local * tempo, in_local, cfg.tempo_limit);
        let (kind, length) = if sync {
            (cfg.transition(), fit_length(cfg.beats, room))
        } else {
            // Too far apart in tempo: a short crossfade without sync.
            (TransitionKind::Crossfade, 4.0)
        };
        if sync {
            // The pitch fader must reach the needed tempo.
            let need = (out_local * tempo / in_local - 1.0).abs() as f32;
            let p = &sh.decks[n.deck];
            if need > p.pitch_range.get() * 0.95 {
                p.pitch_range.set(if need < 0.15 { 0.16 } else { 0.5 });
            }
        }
        self.automix.plan_seq = self.automix.plan_seq.wrapping_add(1).max(1);
        let plan = AutoPlan {
            id: self.automix.plan_seq,
            outgoing: cur,
            incoming: n.deck,
            start_beat: engine_beat(ig, mix_in),
            beats: length,
            kind,
            sync,
            tempo_return_beats: if sync && cfg.tempo_return {
                cfg.return_bars as f64 * 4.0
            } else {
                0.0
            },
            echo_unit: cfg.echo_out.then_some(0),
        };
        self.send_master(Command::Seek {
            deck: n.deck,
            seconds: mix_in,
        });
        self.send_master(Command::StartAtBeat {
            deck: n.deck,
            reference: cur,
            beat: out_beat,
            sync,
        });
        self.send_master(Command::AutoPlan(plan));
        let out_time = engine_time(og, out_beat);
        let a = &mut self.automix;
        a.next = Some(Next {
            stage: Stage::Armed {
                plan_id: plan.id,
                out_time,
            },
            ..n
        });
        a.skip = false;
        a.quiet(300);
    }

    /// Mix points to show on deck `d`: while Automix is on, in grid mode,
    /// or when one was set by hand.
    pub fn mix_marks(&self, d: usize) -> Option<(f64, f64)> {
        let id = self.decks[d].loaded.as_ref()?.id;
        let t = self.library.get(id)?;
        let show = self.automix.state != RunState::Off
            || self.decks[d].pad_mode == crate::ui::deck::PadMode::Grid
            || t.mix_in_manual
            || t.mix_out_manual;
        show.then(|| t.mix_points(self.cfg.automix.beats))
    }

    /// Set a mix point of the track on deck `d` by hand (`None` = automatic).
    pub fn set_mix_point(&mut self, d: usize, out: bool, at: Option<f64>) {
        let Some(id) = self.decks[d].loaded.as_ref().map(|l| l.id) else {
            return;
        };
        if self.library.set_mix_point(id, out, at).is_err() {
            return;
        }
        let what = if out { "Mix-Out" } else { "Mix-In" };
        let msg = match at {
            Some(s) => tf!(
                "{} gesetzt: {}",
                "{} set: {}",
                what,
                crate::ui::widgets::format_time(s)
            ),
            None => tf!("{} wieder automatisch", "{} automatic again", what),
        };
        self.set_status(msg, false);
    }

    /// Seconds until the next transition starts (real time), if known.
    pub fn automix_remaining(&self) -> Option<f64> {
        let cur = self.automix.current?;
        let msh = self.master_sh();
        let st = &msh.deck_status[cur];
        let at = self.automix.transition_at().or_else(|| {
            let id = self.master_loaded(cur)?.id;
            Some(self.library.get(id)?.mix_points(self.cfg.automix.beats).1)
        })?;
        Some(((at - st.position.get()) / st.tempo.get().max(0.01)).max(0.0))
    }

    /// Short status for the header: (text, transition progress).
    pub fn automix_badge(&self) -> Option<(String, Option<f32>)> {
        let msh = self.master_sh();
        let st = &msh.automix;
        match self.automix.state {
            RunState::Off => None,
            RunState::Paused => Some((tr("pausiert").to_string(), None)),
            RunState::Running => {
                if self.automix.armed() && st.phase.get() == phase::TRANSITION {
                    let p = st.progress.get();
                    Some((
                        tf!("Übergang {:.0} %", "Transition {:.0} %", p * 100.0),
                        Some(p),
                    ))
                } else {
                    Some((tr("läuft").to_string(), None))
                }
            }
        }
    }

    /// Progress of a running transition for the waveforms:
    /// (outgoing deck, incoming deck, 0..1).
    pub fn automix_progress(&self) -> Option<(usize, usize, f32)> {
        let st = &self.engine.shared.automix;
        (self.automix.state == RunState::Running
            && self.automix.armed()
            && st.phase.get() == phase::TRANSITION)
            .then(|| {
                (
                    st.outgoing.get() as usize,
                    st.incoming.get() as usize,
                    st.progress.get(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(next_bar(5.2), 8.0);
        assert_eq!(next_bar(7.8), 12.0, "at least half a beat ahead");
        assert_eq!(next_bar(-0.2), 4.0);
        assert_eq!(fit_length(32, 100.0), 32.0);
        assert_eq!(fit_length(32, 20.0), 16.0);
        assert_eq!(fit_length(64, 2.0), 4.0);
        assert!(tempo_matchable(120.0, 126.0, 8.0));
        assert!(!tempo_matchable(120.0, 140.0, 8.0));
        assert!(!tempo_matchable(120.0, 0.0, 8.0));
    }

    #[test]
    fn user_intervention_pauses_automix() {
        let sh = Shared::new();
        let pair = [0, 1];
        let mut a = Automix {
            state: RunState::Running,
            current: Some(0),
            ..Default::default()
        };
        sh.deck_status[0].playing.set(true);
        sh.deck_status[0].duration.set(300.0);
        sh.deck_status[0].position.set(60.0);
        assert!(a.intervention(&sh, pair).is_none(), "first look");
        assert!(a.intervention(&sh, pair).is_none(), "nothing moved");
        // Moving the channel fader of the playing deck.
        sh.decks[0].fader.set(0.7);
        assert!(a.intervention(&sh, pair).is_some(), "fader");
        assert!(a.intervention(&sh, pair).is_none(), "settled again");
        // EQ of the other deck, the crossfader and a kill.
        sh.decks[1].eq[0].set(0.5);
        assert!(a.intervention(&sh, pair).is_some(), "eq");
        sh.mixer.crossfader.set(-0.4);
        assert!(a.intervention(&sh, pair).is_some(), "crossfader");
        sh.decks[1].kill[2].set(true);
        assert!(a.intervention(&sh, pair).is_some(), "kill");
        // Stopping the playing deck (not at its end).
        sh.deck_status[0].playing.set(false);
        assert!(a.intervention(&sh, pair).is_some(), "stop");
        // ... but a track that ran out is no intervention.
        sh.deck_status[0].position.set(299.8);
        assert!(a.intervention(&sh, pair).is_none(), "end of track");
        // Starting the waiting next deck.
        sh.deck_status[0].playing.set(true);
        sh.deck_status[0].position.set(100.0);
        a.next = Some(Next {
            deck: 1,
            id: 5,
            stage: Stage::Loading,
            from_queue: true,
        });
        assert!(a.intervention(&sh, pair).is_none());
        sh.deck_status[1].playing.set(true);
        assert!(a.intervention(&sh, pair).is_some(), "play on the next deck");
        // Automix's own actions are not interventions.
        sh.deck_status[1].playing.set(false);
        let _ = a.intervention(&sh, pair);
        a.quiet(10_000);
        sh.decks[1].fader.set(1.0);
        assert!(a.intervention(&sh, pair).is_none(), "quiet period");
    }

    #[test]
    fn fill_picks_a_matching_unplayed_track() {
        let t = |id: u64, bpm: f64, key: &str, last: Option<u64>| Track {
            id,
            bpm,
            key: key.into(),
            last_played: last,
            ..Default::default()
        };
        let now = 10_000_000;
        let reference = t(1, 124.0, "8A", None);
        let tracks = vec![
            reference.clone(),
            t(2, 140.0, "8A", None),            // tempo too far
            t(3, 125.0, "3B", None),            // key clash
            t(4, 124.0, "8A", Some(now - 600)), // played 10 minutes ago
            t(5, 126.0, "9A", None),            // fits
            t(6, 124.0, "8A", None),            // fits best, but excluded
        ];
        assert_eq!(choose_fill(&tracks, &reference, &[6], now), Some(5));
        assert_eq!(choose_fill(&tracks, &reference, &[], now), Some(6));
        assert_eq!(choose_fill(&tracks, &reference, &[5, 6], now), None);
    }
}
