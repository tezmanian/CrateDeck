//! The real-time mixing engine that runs inside the audio callback.
//!
//! # Real-time rules
//! [`EngineCore::process`] is called from the audio driver's thread. It
//! * never allocates (all buffers are created in [`EngineCore::new`]),
//! * never locks (commands arrive through an `rtrb` ring buffer, parameters
//!   are atomics),
//! * never does I/O or logging (counters are published as atomics and the
//!   GUI thread logs them),
//! * never frees memory: replaced track buffers are sent back to the GUI
//!   thread through a second ring buffer and dropped there.

use std::sync::Arc;

use rtrb::{Consumer, Producer};

use crate::automix::{curves, fader_for_gain, phase, tempo_return_pitch, AutoPlan};
use crate::commands::Command;
use crate::deck::Deck;
use crate::dsp::{channel_fader_gain, crossfader_gains, soft_limit, Smoother, SweepFilter};
use crate::fx::{FxKind, FxState};
use crate::params::{SampleMode, Shared, XfaderAssign, SAMPLER_FX_BIT};
use crate::sampler::{MasterClock, Sampler};
use crate::track::{Garbage, StemBuffers, TrackBuffer};
use crate::{NUM_DECKS, NUM_FX_UNITS};

/// Internal processing block size in frames.
pub const MAX_BLOCK: usize = 512;

/// A start waiting for a beat of another deck.
#[derive(Debug, Clone, Copy)]
struct Armed {
    reference: usize,
    beat: f64,
    sync: bool,
}

/// FX unit settings saved during an echo-out.
#[derive(Debug, Clone, Copy)]
struct EchoSaved {
    unit: usize,
    kind: u32,
    enabled: bool,
    assign: u32,
    stem_mask: u32,
    wet: f32,
}

/// A running Automix plan.
#[derive(Debug, Clone, Copy)]
struct PlanRun {
    plan: AutoPlan,
    phase: u32,
    return_from: f32,
    return_start: f64,
    echo: Option<EchoSaved>,
}

/// The engine state owned by the audio thread.
pub struct EngineCore {
    shared: Arc<Shared>,
    commands: Consumer<Command>,
    garbage: Producer<Garbage>,
    recorder: Option<Producer<f32>>,
    sr: u32,
    decks: Vec<Deck>,
    deck_buf: Vec<Vec<[f32; 2]>>,
    master_buf: Vec<[f32; 2]>,
    cue_buf: Vec<[f32; 2]>,
    fx: Vec<Vec<FxState>>,
    leader: Option<usize>,
    /// Deck chosen as sync master by the user.
    master_pref: Option<usize>,
    /// Counter for the start order of decks.
    start_seq: u64,
    /// Starts waiting for a beat of another deck.
    armed: [Option<Armed>; NUM_DECKS],
    /// Running Automix transition.
    plan: Option<PlanRun>,
    /// Deck whose Automix values are reset after its stop fade (blocks left).
    pending_reset: Option<(usize, u32)>,
    sampler: Sampler,
    preview: crate::preview::PreviewVoice,
    sampler_buf: Vec<[f32; 2]>,
    capture: crate::capture::Capture,
    sampler_vol: Smoother,
    sampler_pfl: Smoother,
    sampler_filter: SweepFilter,
    fader: Vec<Smoother>,
    pfl: Vec<Smoother>,
    master_vol: Smoother,
    cue_mix: Smoother,
    cue_vol: Smoother,
}

impl EngineCore {
    /// Create the engine. All memory is allocated here.
    pub fn new(
        shared: Arc<Shared>,
        sample_rate: u32,
        commands: Consumer<Command>,
        garbage: Producer<Garbage>,
        recorder: Option<Producer<f32>>,
    ) -> Self {
        let srf = sample_rate as f32;
        shared.master.sample_rate.set(sample_rate);
        Self {
            shared,
            commands,
            garbage,
            recorder,
            sr: sample_rate,
            decks: (0..NUM_DECKS).map(|_| Deck::new(sample_rate)).collect(),
            deck_buf: vec![vec![[0.0; 2]; MAX_BLOCK]; NUM_DECKS],
            master_buf: vec![[0.0; 2]; MAX_BLOCK],
            cue_buf: vec![[0.0; 2]; MAX_BLOCK],
            // One state per deck plus one for the sampler channel (index NUM_DECKS).
            fx: (0..NUM_FX_UNITS)
                .map(|_| (0..=NUM_DECKS).map(|_| FxState::new(srf)).collect())
                .collect(),
            leader: None,
            master_pref: None,
            start_seq: 0,
            armed: [None; NUM_DECKS],
            plan: None,
            pending_reset: None,
            sampler: Sampler::new(sample_rate),
            preview: Default::default(),
            capture: crate::capture::Capture::default(),
            sampler_buf: vec![[0.0; 2]; MAX_BLOCK],
            sampler_vol: Smoother::new(0.8, 8.0, srf),
            sampler_pfl: Smoother::new(0.0, 8.0, srf),
            sampler_filter: SweepFilter::new(srf),
            fader: vec![Smoother::new(1.0, 8.0, srf); NUM_DECKS],
            pfl: vec![Smoother::new(0.0, 8.0, srf); NUM_DECKS],
            master_vol: Smoother::new(0.8, 10.0, srf),
            cue_mix: Smoother::new(0.0, 10.0, srf),
            cue_vol: Smoother::new(0.8, 10.0, srf),
        }
    }

    /// Attach the ring buffer for sample recordings (outside the audio thread).
    pub fn set_capture(&mut self, tx: Producer<f32>) {
        self.capture.set_output(tx);
    }

    /// Sample rate the engine runs at.
    pub fn sample_rate(&self) -> u32 {
        self.sr
    }
    fn discard(&mut self, old: Option<Arc<TrackBuffer>>) {
        if let Some(t) = old {
            self.discard_any(Garbage::Track(t));
        }
    }

    fn sampler_mode(&self, k: usize) -> SampleMode {
        self.shared
            .sampler
            .slots
            .get(k)
            .map(|s| SampleMode::from_u32(s.mode.get()))
            .unwrap_or_default()
    }

    /// Tempo reference for the sampler: the SYNC master, else the first
    /// playing deck with a known tempo. Sampled before the decks render.
    fn master_clock(&self) -> Option<MasterClock> {
        let sh = &self.shared;
        let m = self
            .leader
            .filter(|&l| self.decks[l].playing && self.decks[l].bpm > 0.0)
            .or_else(|| {
                (0..NUM_DECKS).find(|&d| self.decks[d].playing && self.decks[d].bpm > 0.0)
            })?;
        let deck = &self.decks[m];
        let p = &sh.decks[m];
        let rate = if p.vinyl.get() {
            deck.tempo
        } else {
            deck.tempo + p.bend.get() as f64
        };
        if rate <= 0.01 {
            return None;
        }
        Some(MasterClock {
            beat: deck.beat_index(),
            frames_per_beat: deck.beat_len() / rate,
            bpm: deck.bpm * rate,
        })
    }

    fn discard_stems(&mut self, old: Option<Arc<StemBuffers>>) {
        if let Some(s) = old {
            self.discard_any(Garbage::Stems(s));
        }
    }

    fn discard_any(&mut self, g: Garbage) {
        if let Err(rtrb::PushError::Full(g)) = self.garbage.push(g) {
            // Queue full (GUI not draining): keep the buffer alive rather
            // than freeing it on the audio thread.
            std::mem::forget(g);
        }
    }

    fn pick_leader(&self, exclude: usize) -> Option<usize> {
        let ok = |i: usize| {
            i != exclude
                && self.decks[i].track.is_some()
                && self.decks[i].bpm > 0.0
                && self.decks[i].playing
        };
        // 1. The deck chosen as master, 2. the current leader, 3. the
        // playing deck that was started first.
        if let Some(m) = self.master_pref.filter(|&m| ok(m)) {
            return Some(m);
        }
        if let Some(l) = self.leader {
            if ok(l) {
                return Some(l);
            }
        }
        (0..NUM_DECKS)
            .filter(|&i| ok(i))
            .min_by_key(|&i| self.decks[i].started)
    }

    fn master_ok(&self, i: usize) -> bool {
        self.decks[i].track.is_some() && self.decks[i].bpm > 0.0 && self.decks[i].playing
    }

    /// Keep the sync master valid (called every block): the chosen master
    /// takes over when it plays; a stopped or ejected master hands over to
    /// the playing deck started first. Followers only change their tempo
    /// target (equal while synced), so nothing jumps.
    fn update_leader(&mut self) {
        let any_sync = self.decks.iter().any(|d| d.sync);
        if !any_sync {
            return;
        }
        if let Some(m) = self.master_pref.filter(|&m| self.master_ok(m)) {
            if self.leader != Some(m) {
                // The new master continues at the tempo the group plays now.
                if let Some(old) = self.leader.filter(|&o| self.decks[o].bpm > 0.0) {
                    let target = self.decks[old].effective_bpm();
                    if self.decks[m].bpm > 0.0 {
                        self.decks[m].tempo = target / self.decks[m].bpm;
                        self.mirror_pitch(m);
                    }
                }
                self.leader = Some(m);
            }
            return;
        }
        if self.leader.is_some_and(|l| self.master_ok(l)) {
            return;
        }
        if let Some(n) = (0..NUM_DECKS)
            .filter(|&i| self.master_ok(i))
            .min_by_key(|&i| self.decks[i].started)
        {
            self.leader = Some(n);
        }
    }

    /// Write a deck's tempo back to its pitch fader (so it stays when it
    /// leads and follows its own fader).
    fn mirror_pitch(&self, d: usize) {
        let p = &self.shared.decks[d];
        let range = p.pitch_range.get().max(0.001) as f64;
        p.pitch
            .set(((self.decks[d].tempo - 1.0) / range).clamp(-1.0, 1.0) as f32);
    }

    fn follow(&mut self, deck: usize, align: bool) {
        self.follow_block(deck, align, 0);
    }

    /// Tempo of a follower for the next `n` frames. Both decks are matched
    /// by their *local* tempo at the current positions. With a variable
    /// grid on either deck the follower is set so it advances exactly as
    /// many beats in this block as the leader – a marker crossed inside the
    /// block (on either deck) then costs no phase, and the tempo changes
    /// over the block instead of jumping.
    fn follow_block(&mut self, deck: usize, align: bool, n: usize) {
        let Some(l) = self.leader else { return };
        if l == deck || self.decks[deck].bpm <= 0.0 || self.decks[l].bpm <= 0.0 {
            return;
        }
        let variable = self.decks[l].grid_variable() || self.decks[deck].grid_variable();
        let mut target = self.decks[l].effective_bpm() / self.decks[deck].bpm;
        if variable && n > 0 && self.decks[l].playing {
            let pl = &self.shared.decks[l];
            let lead = &self.decks[l];
            let rate = if pl.vinyl.get() {
                lead.tempo
            } else {
                lead.tempo + pl.bend.get() as f64
            };
            // On the timelines (slip shadows while they run).
            let beats =
                lead.beat_index_at(lead.timeline_pos() + rate * n as f64) - lead.beat_index();
            let f = &self.decks[deck];
            let to = f.frame_of_beat(f.beat_index() + beats);
            let exact = (to - f.timeline_pos()) / n as f64;
            if exact.is_finite() && exact > 0.0 {
                target = exact;
            }
        }
        self.decks[deck].tempo = target;
        if align && self.decks[l].playing {
            let ph = self.decks[l].beat_phase();
            self.decks[deck].align_phase(ph);
        }
    }

    /// After a grid change on `deck`: keep a running SYNC coupling clean.
    /// The tempo follows every block anyway; the phase is re-aligned exactly
    /// once – of the deck itself if it follows, or of every playing follower
    /// if it leads – instead of drifting or being pulled continuously.
    fn regrid_sync(&mut self, deck: usize) {
        // The leader need not have SYNC pressed itself (it is the reference).
        match self.leader {
            Some(l) if l == deck => {
                for f in 0..NUM_DECKS {
                    if f != deck && self.decks[f].sync && self.decks[f].playing {
                        self.follow(f, true);
                    }
                }
            }
            Some(_) if self.decks[deck].sync && self.decks[deck].playing => self.follow(deck, true),
            _ => {}
        }
    }

    fn handle(&mut self, cmd: Command) {
        let q = self.shared.mixer.quantize.get();
        // SLIP as it is now (hot cues and loops check it when they start).
        for (d, deck) in self.decks.iter_mut().enumerate() {
            deck.slip_mode = self.shared.decks[d].slip.get();
        }
        // Any transport action on a deck cancels its armed start.
        match &cmd {
            Command::Play(d)
            | Command::Pause(d)
            | Command::TogglePlay(d)
            | Command::CueDown(d)
            | Command::Eject(d)
            | Command::HotCue { deck: d, .. }
            | Command::Load { deck: d, .. } => {
                if let Some(a) = self.armed.get_mut(*d) {
                    *a = None;
                }
            }
            _ => {}
        }
        match cmd {
            Command::Load {
                deck,
                track,
                grid,
                cue_point,
                hot_cues,
                start_at,
                play,
            } => {
                if deck < NUM_DECKS {
                    let (old, old_grid) =
                        self.decks[deck].load(track, grid, cue_point, hot_cues, start_at, play);
                    self.discard(old);
                    self.discard_any(Garbage::Grid(old_grid));
                    let s = self.decks[deck].take_stems();
                    self.discard_stems(s);
                    if self.decks[deck].sync {
                        self.follow(deck, true);
                    }
                }
            }
            Command::Eject(d) => {
                if d < NUM_DECKS {
                    let old = self.decks[d].eject();
                    self.discard(old);
                    let s = self.decks[d].take_stems();
                    self.discard_stems(s);
                    if self.leader == Some(d) {
                        self.leader = None;
                    }
                }
            }
            Command::SamplerLoad { slot, buffer } => {
                if let Some(old) = self.sampler.load(slot, buffer) {
                    self.discard_any(Garbage::Sample(old));
                }
            }
            Command::SamplerTrigger(k) => {
                let mode = self.sampler_mode(k);
                self.sampler.trigger(k, mode, q);
            }
            Command::SamplerRelease(k) => {
                let mode = self.sampler_mode(k);
                self.sampler.release(k, mode);
            }
            Command::SamplerStop(k) => self.sampler.stop(k),
            Command::SamplerStopAll => self.sampler.stop_all(),
            Command::SamplerPreview(buf) => {
                if let Some(old) = self.sampler.set_preview(buf) {
                    self.discard_any(Garbage::Sample(old));
                }
            }
            Command::PreviewPlay(buf) => {
                if let Some(old) = self.preview.play(buf) {
                    self.discard_any(Garbage::Preview(old));
                }
            }
            Command::PreviewStop => {
                if let Some(old) = self.preview.stop() {
                    self.discard_any(Garbage::Preview(old));
                }
            }
            Command::SampleCaptureStart { source, beats } => {
                self.capture.start(source, beats, q);
                self.shared.sampler_status.rec_overflow.set(false);
            }
            Command::SampleCaptureStop => self.capture.stop(&self.shared.sampler_status),
            Command::SetBeatgrid {
                deck,
                track_id,
                grid,
            } => {
                if deck < NUM_DECKS {
                    match self.decks[deck].set_beatgrid(track_id, grid) {
                        Ok(old) => {
                            self.discard_any(Garbage::Grid(old));
                            self.regrid_sync(deck);
                        }
                        Err(unused) => self.discard_any(Garbage::Grid(unused)),
                    }
                } else {
                    self.discard_any(Garbage::Grid(grid));
                }
            }
            Command::TogglePlay(d) if d < NUM_DECKS => {
                if self.decks[d].playing {
                    self.decks[d].pause();
                } else {
                    self.start(d);
                }
            }
            Command::Play(d) if d < NUM_DECKS => self.start(d),
            Command::Pause(d) if d < NUM_DECKS => self.decks[d].pause(),
            Command::CueDown(d) if d < NUM_DECKS => self.decks[d].cue_down(q),
            Command::CueUp(d) if d < NUM_DECKS => self.decks[d].cue_up(),
            Command::Seek { deck, seconds } if deck < NUM_DECKS => {
                let to = seconds * self.sr as f64;
                self.decks[deck].jump(to);
            }
            Command::HotCue { deck, index } if deck < NUM_DECKS => {
                let was_playing = self.decks[deck].playing;
                self.decks[deck].hot_cue(index, q);
                if !was_playing && self.decks[deck].playing && self.decks[deck].sync {
                    self.follow(deck, true);
                }
            }
            Command::DeleteHotCue { deck, index } if deck < NUM_DECKS => {
                self.decks[deck].delete_hot_cue(index)
            }
            Command::HotCueUp { deck, index } if deck < NUM_DECKS => {
                self.decks[deck].hot_cue_up(index)
            }
            Command::Reverse { deck, on } if deck < NUM_DECKS => self.decks[deck].set_reverse(on),
            Command::Censor { deck, on } if deck < NUM_DECKS => self.decks[deck].set_censor(on),
            Command::Brake { deck, spinback } if deck < NUM_DECKS => {
                let len = self.brake_frames(deck);
                self.decks[deck].brake(len, spinback);
            }
            Command::LoopRoll { deck, beats, on } if deck < NUM_DECKS => {
                self.decks[deck].loop_roll(beats, on, q)
            }
            Command::Disarm(d) if d < NUM_DECKS => self.armed[d] = None,
            Command::AutoLoop { deck, beats } if deck < NUM_DECKS => {
                self.decks[deck].auto_loop(beats, q)
            }
            Command::LoopIn(d) if d < NUM_DECKS => self.decks[d].loop_in(q),
            Command::LoopOut(d) if d < NUM_DECKS => self.decks[d].loop_out(q),
            Command::ReloopExit(d) if d < NUM_DECKS => self.decks[d].reloop_exit(),
            Command::LoopHalve(d) if d < NUM_DECKS => self.decks[d].scale_loop(0.5),
            Command::LoopDouble(d) if d < NUM_DECKS => self.decks[d].scale_loop(2.0),
            Command::BeatJump { deck, beats } if deck < NUM_DECKS => {
                self.decks[deck].beat_jump(beats)
            }
            Command::SetSync { deck, on } if deck < NUM_DECKS => self.set_sync(deck, on),
            Command::SetMaster(m) => {
                self.master_pref = m.filter(|&d| d < NUM_DECKS);
                self.update_leader();
            }
            Command::SetStems { deck, stems } if deck < NUM_DECKS => {
                let old = self.decks[deck].set_stems(stems);
                self.discard_stems(old);
            }
            Command::ToggleSync(d) if d < NUM_DECKS => {
                let on = !self.decks[d].sync;
                self.set_sync(d, on);
            }
            Command::StartAtBeat {
                deck,
                reference,
                beat,
                sync,
            } => {
                if deck < NUM_DECKS && reference < NUM_DECKS && deck != reference {
                    self.armed[deck] = Some(Armed {
                        reference,
                        beat,
                        sync,
                    });
                }
            }
            Command::AutoPlan(plan) => {
                if plan.outgoing < NUM_DECKS
                    && plan.incoming < NUM_DECKS
                    && plan.outgoing != plan.incoming
                {
                    self.cancel_plan();
                    let ph = if self.decks[plan.incoming].playing {
                        phase::TRANSITION
                    } else {
                        phase::WAITING
                    };
                    self.plan = Some(PlanRun {
                        plan,
                        phase: ph,
                        return_from: 0.0,
                        return_start: 0.0,
                        echo: None,
                    });
                    let st = &self.shared.automix;
                    st.plan_id.set(plan.id);
                    st.outgoing.set(plan.outgoing as u32);
                    st.incoming.set(plan.incoming as u32);
                    st.progress.set(0.0);
                    st.phase.set(ph);
                    self.run_plan();
                }
            }
            Command::AutoCancel => {
                self.cancel_plan();
                self.armed = [None; NUM_DECKS];
            }
            _ => {}
        }
    }

    fn start(&mut self, d: usize) {
        if !self.decks[d].playing {
            self.start_seq += 1;
            self.decks[d].started = self.start_seq;
        }
        self.decks[d].play();
        if self.decks[d].sync {
            if self.leader.is_none() || self.leader == Some(d) {
                self.leader = self.pick_leader(d).or(Some(d));
            }
            self.follow(d, true);
        }
    }

    fn set_sync(&mut self, deck: usize, on: bool) {
        if on {
            self.decks[deck].sync = true;
            match self.pick_leader(deck) {
                Some(l) => {
                    self.leader = Some(l);
                    self.follow(deck, true);
                }
                None => self.leader = Some(deck),
            }
        } else {
            self.decks[deck].sync = false;
            if self.leader == Some(deck) {
                self.leader = None;
            }
        }
    }

    /// Fill an interleaved output buffer with `channels` channels.
    pub fn process(&mut self, out: &mut [f32], channels: usize) {
        // 1. Commands (bounded so a flood can't starve the callback).
        for _ in 0..64 {
            match self.commands.pop() {
                Ok(cmd) => self.handle(cmd),
                Err(_) => break,
            }
        }
        let channels = channels.max(1);
        let total = out.len() / channels;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(MAX_BLOCK);
            self.render_block(n);
            self.write_output(
                &mut out[done * channels..(done + n) * channels],
                channels,
                n,
            );
            done += n;
        }
        self.publish();
    }

    /// Length of BRAKE / SPINBACK on deck `d` in output frames.
    fn brake_frames(&self, d: usize) -> f64 {
        let m = &self.shared.mixer;
        let len = m.brake_len.get().clamp(0.05, 16.0) as f64;
        if m.brake_in_beats.get() {
            let deck = &self.decks[d];
            let rate = deck.tempo.abs().max(0.05);
            len * deck.beat_len() / rate
        } else {
            len * self.sr as f64
        }
    }

    fn render_block(&mut self, n: usize) {
        let sh = Arc::clone(&self.shared);
        let mixer = &sh.mixer;
        // Local tempo of every deck at its position (variable grids).
        for deck in self.decks.iter_mut() {
            deck.refresh_bpm();
        }
        self.update_leader();
        // Tempo: leader/free decks follow their pitch fader; followers
        // follow the leader and mirror the result onto their pitch fader.
        for d in 0..NUM_DECKS {
            let p = &sh.decks[d];
            let following = self.decks[d].sync
                && self.leader.is_some_and(|l| l != d)
                && self.decks[d].bpm > 0.0;
            if p.vinyl.get() {
                // Timecode vinyl: speed and direction come from the turntable;
                // the deck "plays" whenever the record moves.
                let s = p.vinyl_speed.get() as f64;
                self.decks[d].tempo = s;
                if self.decks[d].track.is_some() {
                    self.decks[d].playing = s.abs() > 0.002;
                }
            } else if !following {
                self.decks[d].tempo = 1.0 + p.pitch.get() as f64 * p.pitch_range.get() as f64;
            }
        }
        for d in 0..NUM_DECKS {
            if self.decks[d].sync && self.leader.is_some_and(|l| l != d) && !sh.decks[d].vinyl.get()
            {
                self.follow_block(d, false, n);
                let range = sh.decks[d].pitch_range.get().max(0.001) as f64;
                let pitch = ((self.decks[d].tempo - 1.0) / range).clamp(-1.0, 1.0);
                sh.decks[d].pitch.set(pitch as f32);
            }
        }
        // Sampler: clock taken before the decks advance in this block.
        let clock = self.master_clock();
        let quant = mixer.quantize.get();
        self.sampler
            .render(&mut self.sampler_buf[..n], &sh.sampler, clock, quant);
        // Automix: automation for this block, then armed starts (a deck
        // that starts inside the block renders silence up to that frame).
        self.run_plan();
        let starts = self.armed_starts(n);
        // Decks → channel strips.
        for (d, start) in starts.iter().enumerate() {
            match *start {
                Some((k, late)) => {
                    let k = k.min(n);
                    if k > 0 {
                        self.render_deck(&sh, d, 0, k);
                    }
                    self.trigger_start(d, late);
                    if k < n {
                        self.render_deck(&sh, d, k, n);
                    }
                }
                None => self.render_deck(&sh, d, 0, n),
            }
        }
        // Effect units (pre-fader, per routed deck).
        for u in 0..NUM_FX_UNITS {
            let fp = &sh.fx[u];
            let enabled = fp.enabled.get();
            let kind = FxKind::from_u32(fp.kind.get());
            let wet = fp.wet.get();
            let param = fp.param.get();
            let beats = fp.beats.get();
            let mask = fp.assign.get();
            let stem_mask = fp.stem_mask.get();
            for d in 0..NUM_DECKS {
                // Routed to single stems (and stems ready): the deck handles
                // it before the stem mix, not here.
                let stems_only = (stem_mask >> (4 * d)) & 0xF != 0 && self.decks[d].has_stems();
                let routed = mask & (1 << d) != 0 && !stems_only;
                let st = &mut self.fx[u][d];
                if st.idle(enabled && routed) {
                    continue;
                }
                let bpm = self.decks[d].effective_bpm();
                let beat_sec = if bpm > 1.0 { (60.0 / bpm) as f32 } else { 0.5 };
                for f in self.deck_buf[d][..n].iter_mut() {
                    st.process(f, kind, enabled && routed, wet, param, beats, beat_sec);
                }
            }
        }
        // Effect units routed to the sampler channel.
        for u in 0..NUM_FX_UNITS {
            let fp = &sh.fx[u];
            let enabled = fp.enabled.get();
            let routed = fp.assign.get() & SAMPLER_FX_BIT != 0;
            let st = &mut self.fx[u][NUM_DECKS];
            if st.idle(enabled && routed) {
                continue;
            }
            let kind = FxKind::from_u32(fp.kind.get());
            let (wet, param, beats) = (fp.wet.get(), fp.param.get(), fp.beats.get());
            let beat_sec = clock.map(|c| (60.0 / c.bpm) as f32).unwrap_or(0.5);
            for f in self.sampler_buf[..n].iter_mut() {
                st.process(f, kind, enabled && routed, wet, param, beats, beat_sec);
            }
        }
        // Mix.
        let (xa, xb) = crossfader_gains(mixer.crossfader.get(), mixer.xfader_curve.get());
        for f in self.master_buf[..n].iter_mut() {
            *f = [0.0; 2];
        }
        for f in self.cue_buf[..n].iter_mut() {
            *f = [0.0; 2];
        }
        for d in 0..NUM_DECKS {
            // Empty decks cost nothing (their buffer is silent anyway).
            if self.decks[d].track.is_none() {
                continue;
            }
            let p = &sh.decks[d];
            let xf = match XfaderAssign::from_u32(p.xfader_assign.get()) {
                XfaderAssign::A => xa,
                XfaderAssign::B => xb,
                XfaderAssign::Thru => 1.0,
            };
            let fader_target = channel_fader_gain(p.fader.get()) * xf * p.auto_vol.get();
            let pfl_target = if p.pfl.get() { 1.0 } else { 0.0 };
            let (mut pk_l, mut pk_r) = (0.0f32, 0.0f32);
            for i in 0..n {
                let s = self.deck_buf[d][i];
                pk_l = pk_l.max(s[0].abs());
                pk_r = pk_r.max(s[1].abs());
                let g = self.fader[d].next(fader_target);
                let c = self.pfl[d].next(pfl_target);
                self.master_buf[i][0] += s[0] * g;
                self.master_buf[i][1] += s[1] * g;
                self.cue_buf[i][0] += s[0] * c;
                self.cue_buf[i][1] += s[1] * c;
            }
            sh.deck_status[d].peak[0].fetch_max(pk_l);
            sh.deck_status[d].peak[1].fetch_max(pk_r);
        }
        // Sampler channel: filter, volume, PFL – not through the crossfader.
        {
            let sp = &sh.sampler;
            let vol = sp.volume.get();
            let filter = sp.filter.get();
            let pfl_target = if sp.pfl.get() { 1.0 } else { 0.0 };
            let (mut pk_l, mut pk_r) = (0.0f32, 0.0f32);
            for i in 0..n {
                let mut s = self.sampler_buf[i];
                self.sampler_filter.process(&mut s, filter);
                let g = self.sampler_vol.next(vol);
                let c = self.sampler_pfl.next(pfl_target);
                pk_l = pk_l.max((s[0] * g).abs());
                pk_r = pk_r.max((s[1] * g).abs());
                self.master_buf[i][0] += s[0] * g;
                self.master_buf[i][1] += s[1] * g;
                self.cue_buf[i][0] += s[0] * c;
                self.cue_buf[i][1] += s[1] * c;
            }
            sh.sampler_status.peak[0].fetch_max(pk_l);
            sh.sampler_status.peak[1].fetch_max(pk_r);
        }
        // Master bus.
        let mv = mixer.master_volume.get();
        let limiter = mixer.limiter.get();
        let (mut ml, mut mr) = (0.0f32, 0.0f32);
        let recording = sh.master.recording.get();
        let mut dropped = 0u64;
        for f in self.master_buf[..n].iter_mut() {
            let g = self.master_vol.next(mv);
            let mut l = f[0] * g;
            let mut r = f[1] * g;
            if limiter {
                l = soft_limit(l);
                r = soft_limit(r);
            }
            *f = [l, r];
            ml = ml.max(l.abs());
            mr = mr.max(r.abs());
            if recording {
                if let Some(rec) = self.recorder.as_mut() {
                    if rec.slots() >= 2 {
                        let _ = rec.push(l);
                        let _ = rec.push(r);
                    } else {
                        dropped += 2;
                    }
                }
            }
        }
        if recording {
            sh.master.rec_frames.add(n as u64);
            if dropped > 0 {
                sh.master.rec_dropped.add(dropped);
            }
        }
        sh.master.peak[0].fetch_max(ml);
        sh.master.peak[1].fetch_max(mr);
        // Sample recording: master (after the master volume) or a deck
        // (after EQ and FX, before fader and crossfader).
        {
            let src = self.capture.source();
            let block = if src >= crate::capture::source::DECK0
                && ((src - crate::capture::source::DECK0) as usize) < NUM_DECKS
            {
                &self.deck_buf[(src - crate::capture::source::DECK0) as usize][..n]
            } else {
                &self.master_buf[..n]
            };
            self.capture.process(block, clock, &sh.sampler_status);
        }
        // Sample preview: headphones only (sampler PFL path).
        if let Some(done) = self.sampler.render_preview(&mut self.cue_buf[..n]) {
            self.discard_any(Garbage::Sample(done));
        }
        // Library preview: headphones only, never on the master.
        if let Some(done) = self
            .preview
            .render(&mut self.cue_buf[..n], self.sr, 1.0, &sh.preview)
        {
            self.discard_any(Garbage::Preview(done));
        }
        // Headphone bus: blend cue and master.
        let cm = mixer.cue_mix.get();
        let cv = mixer.cue_volume.get();
        let mut cp = 0.0f32;
        for i in 0..n {
            let m = self.cue_mix.next(cm);
            let v = self.cue_vol.next(cv);
            let c = self.cue_buf[i];
            let mm = self.master_buf[i];
            let l = soft_limit((c[0] * (1.0 - m) + mm[0] * m) * v);
            let r = soft_limit((c[1] * (1.0 - m) + mm[1] * m) * v);
            self.cue_buf[i] = [l, r];
            cp = cp.max(l.abs()).max(r.abs());
        }
        sh.master.cue_peak.fetch_max(cp);
    }

    /// Render frames `from..to` of deck `d` into its buffer.
    fn render_deck(&mut self, sh: &Shared, d: usize, from: usize, to: usize) {
        let p = &sh.decks[d];
        // Vinyl control: the turntable alone sets the speed (no bend).
        let rate = if p.vinyl.get() {
            self.decks[d].tempo
        } else {
            self.decks[d].tempo + p.bend.get() as f64
        };
        let hq = sh.mixer.keylock_hq.get();
        self.decks[d].channel_fx = sh.mixer.channel_fx.get();
        self.decks[d].eq_model = sh.mixer.eq_model.get();
        let buf = &mut self.deck_buf[d][from..to];
        self.decks[d].render(buf, p, rate, hq, &sh.fx[..], d);
    }

    /// Armed starts that fall into the next `n` frames: (frame offset in
    /// the block, output frames the reference is already past the beat).
    fn armed_starts(&mut self, n: usize) -> [Option<(usize, f64)>; NUM_DECKS] {
        let mut out = [None; NUM_DECKS];
        for (d, slot) in out.iter_mut().enumerate() {
            let Some(a) = self.armed[d] else { continue };
            if self.decks[d].track.is_none() {
                self.armed[d] = None;
                continue;
            }
            let r = &self.decks[a.reference];
            if !r.playing || r.track.is_none() {
                continue;
            }
            let rate = r.tempo + self.shared.decks[a.reference].bend.get() as f64;
            if rate <= 0.01 {
                continue;
            }
            // Exact on the reference's grid (also across tempo markers).
            let frames = (r.frame_of_beat(a.beat) - r.timeline_pos()) / rate;
            if frames < n as f64 {
                let k = frames.max(0.0).ceil();
                *slot = Some((k as usize, k - frames));
            }
        }
        out
    }

    /// Start an armed deck now. `late`: output frames the reference is
    /// already past the beat (sub-sample correction, or a late start).
    fn trigger_start(&mut self, d: usize, late: f64) {
        let Some(a) = self.armed[d].take() else {
            return;
        };
        if !self.decks[d].playing {
            self.start_seq += 1;
            self.decks[d].started = self.start_seq;
        }
        if a.sync && self.decks[d].bpm > 0.0 {
            self.decks[d].sync = true;
            if !self.leader.is_some_and(|l| l != d && self.master_ok(l)) {
                self.leader = Some(a.reference);
            }
            self.follow(d, false);
        }
        let rate = self.decks[d].tempo + self.shared.decks[d].bend.get() as f64;
        // Keep the phase: advance by what the reference already played
        // (only within a beat; a much later start just starts).
        if late > 0.0 && rate > 0.0 && late * rate < self.decks[d].beat_len() {
            self.decks[d].pos += late * rate;
        }
        self.decks[d].play();
        if let Some(run) = self.plan.as_mut() {
            if run.plan.incoming == d && run.phase == phase::WAITING {
                run.phase = phase::TRANSITION;
                self.shared.automix.phase.set(phase::TRANSITION);
            }
        }
    }

    /// Evaluate the Automix plan for this block.
    fn run_plan(&mut self) {
        if let Some((d, left)) = self.pending_reset {
            if left == 0 {
                self.shared.decks[d].reset_auto();
                self.pending_reset = None;
            } else {
                self.pending_reset = Some((d, left - 1));
            }
        }
        let Some(mut run) = self.plan else {
            return;
        };
        let sh = Arc::clone(&self.shared);
        let pl = run.plan;
        let (o, i) = (pl.outgoing, pl.incoming);
        let (po, pi) = (&sh.decks[o], &sh.decks[i]);
        let beat_i = self.decks[i].beat_index();
        match run.phase {
            phase::WAITING | phase::TRANSITION => {
                let t = if run.phase == phase::TRANSITION && pl.beats > 0.0 {
                    ((beat_i - pl.start_beat) / pl.beats).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let m = curves(pl.kind, t);
                po.auto_vol.set(m.out_vol);
                po.auto_eq[0].set(m.out_low);
                po.auto_eq[1].set(m.out_high);
                po.auto_eq[2].set(m.out_high);
                po.auto_hpf.set(m.out_hpf);
                pi.auto_vol.set(m.in_vol);
                pi.auto_eq[0].set(m.in_low);
                pi.auto_eq[1].set(m.in_high);
                pi.auto_eq[2].set(m.in_high);
                pi.auto_hpf.set(0.0);
                // Echo-out over the last quarter.
                if let Some(u) = pl.echo_unit.filter(|&u| u < NUM_FX_UNITS) {
                    if run.phase == phase::TRANSITION && t >= 0.75 && run.echo.is_none() {
                        let f = &sh.fx[u];
                        run.echo = Some(EchoSaved {
                            unit: u,
                            kind: f.kind.get(),
                            enabled: f.enabled.get(),
                            assign: f.assign.get(),
                            stem_mask: f.stem_mask.get(),
                            wet: f.wet.get(),
                        });
                        f.kind.set(FxKind::Echo as u32);
                        f.assign.set(1 << o);
                        f.stem_mask.set(f.stem_mask.get() & !(0xF << (4 * o)));
                        f.wet.set(f.wet.get().max(0.5));
                        f.enabled.set(true);
                    }
                }
                sh.automix.progress.set(t);
                if run.phase == phase::TRANSITION && t >= 1.0 {
                    self.end_transition(&mut run, beat_i);
                }
            }
            phase::TEMPO_RETURN => {
                let done = beat_i - run.return_start;
                pi.pitch.set(tempo_return_pitch(
                    run.return_from,
                    done,
                    pl.tempo_return_beats,
                ));
                if done >= pl.tempo_return_beats {
                    pi.pitch.set(0.0);
                    run.phase = phase::DONE;
                }
            }
            _ => {}
        }
        sh.automix.phase.set(run.phase);
        self.plan = if run.phase == phase::DONE {
            None
        } else {
            Some(run)
        };
    }

    /// The transition reached its end: stop the old deck, hand over.
    fn end_transition(&mut self, run: &mut PlanRun, beat_i: f64) {
        let pl = run.plan;
        let (o, i) = (pl.outgoing, pl.incoming);
        self.decks[o].pause();
        // The old deck's values are reset once its stop fade is over.
        self.pending_reset = Some((o, 2));
        self.shared.decks[i].reset_auto();
        self.restore_echo(run);
        if self.decks[i].sync && pl.sync {
            self.decks[i].sync = false;
            if self.leader.is_some_and(|l| l == o || l == i) {
                self.leader = None;
            }
            // The tempo stays where it is (the pitch fader shows it).
            self.mirror_pitch(i);
        }
        if pl.sync && pl.tempo_return_beats > 0.0 {
            run.phase = phase::TEMPO_RETURN;
            run.return_from = self.shared.decks[i].pitch.get();
            run.return_start = beat_i;
        } else {
            run.phase = phase::DONE;
        }
    }

    fn restore_echo(&self, run: &mut PlanRun) {
        if let Some(e) = run.echo.take() {
            let f = &self.shared.fx[e.unit];
            f.kind.set(e.kind);
            f.enabled.set(e.enabled);
            f.assign.set(e.assign);
            f.stem_mask.set(e.stem_mask);
            f.wet.set(e.wet);
        }
    }

    /// Stop the plan: playing decks keep their sound (the automation moves
    /// into the faders and knobs), the others go back to neutral.
    fn cancel_plan(&mut self) {
        if let Some((d, _)) = self.pending_reset.take() {
            self.shared.decks[d].reset_auto();
        }
        let Some(mut run) = self.plan.take() else {
            return;
        };
        let sh = Arc::clone(&self.shared);
        for d in [run.plan.outgoing, run.plan.incoming] {
            let p = &sh.decks[d];
            if self.decks[d].playing && !p.auto_neutral() {
                let g = channel_fader_gain(p.fader.get()) * p.auto_vol.get();
                p.fader.set(fader_for_gain(g));
                for b in 0..3 {
                    p.eq[b].set(p.eq[b].get() * p.auto_eq[b].get());
                }
                // The high-pass moves into the knob only if it is the filter.
                if sh.mixer.channel_fx.get() == 0 {
                    p.filter
                        .set((p.filter.get() + p.auto_hpf.get()).clamp(-1.0, 1.0));
                }
            }
            p.reset_auto();
        }
        self.restore_echo(&mut run);
        sh.automix.phase.set(phase::IDLE);
        sh.automix.progress.set(0.0);
    }

    fn write_output(&mut self, out: &mut [f32], channels: usize, n: usize) {
        let mixer = &self.shared.mixer;
        let mc = mixer.master_channel.get() as usize;
        let cc = mixer.cue_channel.get() as usize;
        let split = mixer.cue_split.get();
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for i in 0..n {
            let frame = &mut out[i * channels..(i + 1) * channels];
            let m = self.master_buf[i];
            let c = self.cue_buf[i];
            if channels == 1 {
                frame[0] = 0.5 * (m[0] + m[1]);
                continue;
            }
            if split && channels == 2 {
                frame[0] = 0.5 * (c[0] + c[1]);
                frame[1] = 0.5 * (m[0] + m[1]);
                continue;
            }
            let mc = if mc + 1 < channels { mc } else { 0 };
            frame[mc] = m[0];
            frame[mc + 1] = m[1];
            if cc != u32::MAX as usize && cc + 1 < channels && cc != mc {
                frame[cc] = c[0];
                frame[cc + 1] = c[1];
            }
        }
    }

    fn publish(&self) {
        // Timestamp once per callback (a cheap clock read, no syscall-heavy work).
        let stamp = self.shared.epoch.elapsed().as_nanos() as u64;
        self.sampler.publish(&self.shared.sampler_status);
        for (d, deck) in self.decks.iter().enumerate() {
            let st = &self.shared.deck_status[d];
            deck.publish(st, stamp);
            st.leader.set(self.leader == Some(d) && deck.sync);
            st.armed.set(self.armed[d].is_some());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HOT_CUES;

    fn setup() -> (EngineCore, Producer<Command>, Arc<Shared>) {
        let shared = Arc::new(Shared::new());
        let (tx, rx) = rtrb::RingBuffer::new(64);
        let (gtx, _grx) = rtrb::RingBuffer::new(8);
        (
            EngineCore::new(shared.clone(), 48_000, rx, gtx, None),
            tx,
            shared,
        )
    }

    fn track(id: u64, secs: f64) -> Arc<TrackBuffer> {
        let n = (secs * 48_000.0) as usize;
        let s: Vec<f32> = (0..n * 2)
            .map(|i| ((i / 2) as f32 * 0.02).sin() * 0.5)
            .collect();
        Arc::new(TrackBuffer::new(id, s, 48_000))
    }

    fn load(tx: &mut Producer<Command>, deck: usize, id: u64, bpm: f64, play: bool) {
        tx.push(Command::Load {
            deck,
            track: track(id, 30.0),
            grid: Arc::new(analysis::grid::BeatGrid::constant(bpm, 0.0)),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 0.0,
            play,
        })
        .unwrap();
    }

    /// Deck A plays at 120 BPM, deck B waits at its mix-in (beat 4).
    fn automix_pair(in_bpm: f64) -> (EngineCore, Producer<Command>, Arc<Shared>) {
        let (e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 120.0, true);
        load(&mut tx, 1, 2, in_bpm, false);
        tx.push(Command::Seek {
            deck: 1,
            seconds: 4.0 * 60.0 / in_bpm,
        })
        .unwrap();
        (e, tx, sh)
    }

    fn arm_transition(tx: &mut Producer<Command>, beats: f64, tempo_return_beats: f64) {
        tx.push(Command::StartAtBeat {
            deck: 1,
            reference: 0,
            beat: 8.0,
            sync: true,
        })
        .unwrap();
        tx.push(Command::AutoPlan(AutoPlan {
            id: 7,
            outgoing: 0,
            incoming: 1,
            start_beat: 4.0,
            beats,
            kind: crate::automix::TransitionKind::EqSwap,
            sync: true,
            tempo_return_beats,
            echo_unit: None,
        }))
        .unwrap();
    }

    #[test]
    fn automix_start_is_on_the_bar_and_the_old_deck_falls_silent() {
        let (mut e, mut tx, sh) = automix_pair(120.0);
        arm_transition(&mut tx, 8.0, 0.0);
        // An odd buffer size, so the start falls inside a block.
        let mut out = vec![0.0f32; 2 * 333];
        let mut started = false;
        for _ in 0..3000 {
            e.process(&mut out, 2);
            if e.decks[1].playing && !started {
                started = true;
                assert_eq!(sh.automix.phase.get(), phase::TRANSITION);
                // Frames each deck is past its bar start: equal within 1 sample.
                let past_ref = e.decks[0].pos - 8.0 * e.decks[0].beat_len();
                let past_in = e.decks[1].pos - 4.0 * e.decks[1].beat_len();
                assert!(
                    (past_ref - past_in).abs() <= 1.0,
                    "reference {past_ref} vs incoming {past_in}"
                );
                assert!((0.0..333.0).contains(&past_ref), "started in this callback");
            }
            if sh.automix.phase.get() == phase::DONE {
                break;
            }
        }
        assert!(started, "incoming deck never started");
        assert_eq!(sh.automix.phase.get(), phase::DONE);
        assert!(!e.decks[0].playing, "old deck stopped");
        assert!(e.decks[1].playing && !e.decks[1].sync);
        for _ in 0..10 {
            e.process(&mut out, 2);
        }
        let old_peak = e.deck_buf[0][..333]
            .iter()
            .fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        assert!(old_peak < 1e-6, "old deck is silent ({old_peak})");
        assert!(out.iter().any(|v| v.abs() > 0.05), "new deck is audible");
        assert!(sh.decks[0].auto_neutral() && sh.decks[1].auto_neutral());
    }

    #[test]
    fn automix_tempo_returns_to_the_original_after_the_set_bars() {
        let (mut e, mut tx, sh) = automix_pair(126.0);
        arm_transition(&mut tx, 8.0, 16.0);
        let mut out = vec![0.0f32; 2 * 256];
        let (mut ret_start, mut done_at) = (None, None);
        for _ in 0..4000 {
            e.process(&mut out, 2);
            let ph = sh.automix.phase.get();
            if ph == phase::TEMPO_RETURN && ret_start.is_none() {
                ret_start = Some(e.decks[1].beat_index());
                // While mixing it played at the tempo of deck A.
                assert!((e.decks[1].effective_bpm() - 120.0).abs() < 0.05);
            }
            if ph == phase::DONE {
                done_at = Some(e.decks[1].beat_index());
                break;
            }
        }
        let (a, b) = (ret_start.expect("tempo return"), done_at.expect("done"));
        assert!((b - a - 16.0).abs() < 0.5, "returned after {} beats", b - a);
        e.process(&mut out, 2);
        assert!((e.decks[1].tempo - 1.0).abs() < 1e-6, "original tempo");
        assert_eq!(sh.decks[1].pitch.get(), 0.0);
    }

    #[test]
    fn automix_cancel_keeps_the_sound_and_transport_disarms() {
        let (mut e, mut tx, sh) = automix_pair(120.0);
        arm_transition(&mut tx, 16.0, 0.0);
        let mut out = vec![0.0f32; 2 * 512];
        while sh.automix.progress.get() < 0.3 {
            e.process(&mut out, 2);
        }
        let heard =
            |p: &crate::params::DeckParams| channel_fader_gain(p.fader.get()) * p.auto_vol.get();
        let before = [heard(&sh.decks[0]), heard(&sh.decks[1])];
        let low_before = sh.decks[1].eq[0].get() * sh.decks[1].auto_eq[0].get();
        tx.push(Command::AutoCancel).unwrap();
        e.process(&mut out, 2);
        assert_eq!(sh.automix.phase.get(), phase::IDLE);
        assert!(sh.decks[0].auto_neutral() && sh.decks[1].auto_neutral());
        let after = [heard(&sh.decks[0]), heard(&sh.decks[1])];
        for k in 0..2 {
            assert!((before[k] - after[k]).abs() < 1e-4, "deck {k} level jumped");
        }
        assert!((sh.decks[1].eq[0].get() - low_before).abs() < 1e-6);
        // A pause on an armed deck cancels its start.
        let (mut e, mut tx, _sh) = automix_pair(120.0);
        arm_transition(&mut tx, 8.0, 0.0);
        tx.push(Command::Pause(1)).unwrap();
        for _ in 0..400 {
            e.process(&mut out, 2);
        }
        assert!(!e.decks[1].playing, "user pause wins over the armed start");
    }

    /// A click (2 ms, 1 kHz) on every beat at exactly `bpm`.
    fn click_track(id: u64, bpm: f64, secs: f64) -> Arc<TrackBuffer> {
        let sr = 48_000.0;
        let n = (secs * sr) as usize;
        let mut s = vec![0.0f32; n * 2];
        let mut k = 0usize;
        loop {
            let t0 = (k as f64 * 60.0 / bpm * sr).round() as usize;
            if t0 + 96 >= n {
                break;
            }
            for i in 0..96 {
                let v = (std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin()
                    * 0.8
                    * (1.0 - i as f32 / 96.0);
                s[2 * (t0 + i)] = v;
                s[2 * (t0 + i) + 1] = v;
            }
            k += 1;
        }
        Arc::new(TrackBuffer::new(id, s, 48_000))
    }

    #[derive(Clone, Copy, Debug)]
    struct DriftCase {
        /// B follows with SYNC (else: computed pitch fader value).
        sync: bool,
        keylock: bool,
        hq: bool,
        key_shift: f32,
        /// A goes +4 % after 60 s (B follows: SYNC or new fader value).
        tempo_change: bool,
    }

    /// Plays A (96 BPM clicks) and B (86 BPM clicks brought to 96) for
    /// 3 minutes and returns the largest distance (ms) between A's clicks and
    /// the nearest click of B over the last 10 seconds.
    fn drift_ms(c: DriftCase) -> f64 {
        let (mut e, mut tx, sh) = setup();
        let secs = 240.0;
        for (d, bpm) in [(0usize, 96.0), (1, 86.0)] {
            tx.push(Command::Load {
                deck: d,
                track: click_track(d as u64 + 1, bpm, secs),
                grid: Arc::new(analysis::grid::BeatGrid::constant(bpm, 0.0)),
                cue_point: 0.0,
                hot_cues: [None; HOT_CUES],
                start_at: 0.0,
                play: true,
            })
            .unwrap();
            let p = &sh.decks[d];
            p.keylock.set(c.keylock);
            p.pitch_range.set(0.16);
        }
        sh.mixer.keylock_hq.set(c.hq);
        sh.decks[1].key_shift.set(c.key_shift);
        let fader_for = |a_tempo: f64| ((96.0 * a_tempo / 86.0 - 1.0) / 0.16) as f32;
        if c.sync {
            tx.push(Command::SetSync { deck: 1, on: true }).unwrap();
        } else {
            sh.decks[1].pitch.set(fader_for(1.0));
        }
        let block = 256usize;
        let mut out = vec![0.0f32; 2 * block];
        let total = (180.0 * 48_000.0) as usize;
        let mut onsets: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        let mut last = [-1e9f64; 2];
        let mut frame = 0usize;
        while frame < total {
            if c.tempo_change && frame == (60 * 48_000 / block) * block {
                // +4 % on A (pitch 0.25 at ±16 %).
                sh.decks[0].pitch.set(0.25);
                if !c.sync {
                    sh.decks[1].pitch.set(fader_for(1.04));
                }
            }
            e.process(&mut out, 2);
            for d in 0..2 {
                for (i, f) in e.deck_buf[d][..block].iter().enumerate() {
                    let t = (frame + i) as f64 / 48_000.0;
                    if f[0].abs() > 0.1 && t - last[d] > 0.2 {
                        onsets[d].push(t);
                        last[d] = t;
                    }
                }
            }
            frame += block;
        }
        let late: Vec<f64> = onsets[0].iter().copied().filter(|t| *t > 170.0).collect();
        assert!(late.len() > 10, "{c:?}: A clicks {}", late.len());
        let late_b = onsets[1].iter().filter(|t| **t > 170.0).count();
        assert!(late_b + 1 >= late.len(), "{c:?}: B lost clicks ({late_b})");
        late.iter()
            .map(|a| {
                onsets[1]
                    .iter()
                    .map(|b| (a - b).abs())
                    .fold(f64::MAX, f64::min)
                    * 1000.0
            })
            .fold(0.0, f64::max)
    }

    /// Click track: 120 BPM for 32 beats from 0 s, then 124 BPM.
    fn tempo_change_track(id: u64, secs: f64) -> (Arc<TrackBuffer>, analysis::grid::BeatGrid) {
        use analysis::grid::{BeatGrid, GridMarker};
        let grid = BeatGrid::from_markers(vec![
            GridMarker {
                time: 0.0,
                beat: 0,
                bpm: 120.0,
            },
            GridMarker {
                time: 16.0,
                beat: 32,
                bpm: 124.0,
            },
        ]);
        let sr = 48_000.0;
        let n = (secs * sr) as usize;
        let mut s = vec![0.0f32; n * 2];
        for (t, _) in grid.beats_in(0.0, secs - 0.01) {
            let t0 = (t * sr).round() as usize;
            for i in 0..96.min(n.saturating_sub(t0)) {
                let v = (std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin()
                    * 0.8
                    * (1.0 - i as f32 / 96.0);
                s[2 * (t0 + i)] = v;
                s[2 * (t0 + i) + 1] = v;
            }
        }
        (Arc::new(TrackBuffer::new(id, s, 48_000)), grid)
    }

    /// Deck A plays clicks at 100 BPM, deck B (tempo change 120 → 124 at
    /// 16 s) follows with SYNC. `action` 1: an 1/4-beat loop roll on B for 8
    /// beats from 13 s (across the tempo marker), 2: CENSOR for 8 beats,
    /// 3: a scratch with SLIP. Returns (B's position, B's phase − A's phase)
    /// at 20 s.
    fn slip_run(action: u8) -> (f64, f64) {
        let (mut e, mut tx, sh) = setup();
        let (vt, vg) = tempo_change_track(2, 60.0);
        tx.push(Command::Load {
            deck: 0,
            track: click_track(1, 100.0, 60.0),
            grid: Arc::new(analysis::grid::BeatGrid::constant(100.0, 0.0)),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 0.0,
            play: true,
        })
        .unwrap();
        tx.push(Command::Load {
            deck: 1,
            track: vt,
            grid: Arc::new(vg),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 0.3,
            play: true,
        })
        .unwrap();
        tx.push(Command::SetSync { deck: 1, on: true }).unwrap();
        sh.decks[1].slip.set(action == 3);
        let block = 256;
        let mut out = vec![0.0f32; 2 * block];
        let (mut frame, mut began, mut released) = (0usize, None, false);
        while frame < 20 * 48_000 {
            if action != 0 && frame >= 13 * 48_000 && began.is_none() {
                match action {
                    1 => tx
                        .push(Command::LoopRoll {
                            deck: 1,
                            beats: 0.25,
                            on: true,
                        })
                        .unwrap(),
                    2 => tx.push(Command::Censor { deck: 1, on: true }).unwrap(),
                    _ => sh.decks[1].jog_touch.set(true),
                }
                began = Some(e.decks[1].beat_index());
            }
            if let Some(b0) = began {
                if action == 3 && !released {
                    sh.decks[1]
                        .jog_delta
                        .add(if frame % 9_600 < 4_800 { 0.002 } else { -0.004 });
                }
                if !released && e.decks[1].beat_index() >= b0 + 8.0 {
                    match action {
                        1 => tx
                            .push(Command::LoopRoll {
                                deck: 1,
                                beats: 0.25,
                                on: false,
                            })
                            .unwrap(),
                        2 => tx.push(Command::Censor { deck: 1, on: false }).unwrap(),
                        _ => sh.decks[1].jog_touch.set(false),
                    }
                    released = true;
                }
            }
            e.process(&mut out, 2);
            frame += block;
        }
        assert!(action == 0 || released, "action {action} ended");
        assert!(e.decks[1].slip_position().is_none());
        let mut ph = e.decks[1].beat_phase() - e.decks[0].beat_phase();
        ph -= ph.round();
        (e.decks[1].pos, ph)
    }

    #[test]
    fn slip_roll_censor_and_scratch_end_exactly_in_time_with_the_sync_master() {
        let (reference, ph0) = slip_run(0);
        assert!(ph0.abs() < 1e-6, "synced: phase {ph0}");
        for action in [1, 2, 3] {
            let (pos, ph) = slip_run(action);
            assert!(
                (pos - reference).abs() <= 1.0,
                "action {action}: {pos} vs {reference}"
            );
            assert!(ph.abs() < 1e-6, "action {action}: phase {ph}");
        }
    }

    /// Mix Point Link: B is armed on bar 5 (beat 16) of A without an
    /// Automix plan. It starts exactly there, synced, and no fader, EQ or
    /// Automix value changes.
    #[test]
    fn link_start_is_exactly_on_the_bar_and_leaves_the_faders() {
        let (mut e, mut tx, sh) = automix_pair(126.0);
        sh.decks[0].fader.set(0.9);
        sh.decks[1].fader.set(0.2);
        sh.decks[1].eq[0].set(0.5);
        sh.mixer.crossfader.set(-0.3);
        tx.push(Command::StartAtBeat {
            deck: 1,
            reference: 0,
            beat: 16.0,
            sync: true,
        })
        .unwrap();
        let mut out = vec![0.0f32; 2 * 333];
        let mut started = false;
        for _ in 0..2_000 {
            e.process(&mut out, 2);
            assert_eq!(sh.deck_status[1].armed.get(), !e.decks[1].playing);
            if e.decks[1].playing && !started {
                started = true;
                // Frames past the bar on A and past the mix-in on B (at A's
                // tempo) are the same within one sample.
                let past_ref = e.decks[0].pos - 16.0 * e.decks[0].beat_len();
                let past_in = (e.decks[1].pos - 4.0 * e.decks[1].beat_len()) / e.decks[1].tempo;
                assert!(
                    (past_ref - past_in).abs() <= 1.0,
                    "reference {past_ref} vs incoming {past_in}"
                );
                assert!((0.0..333.0).contains(&past_ref), "started in this callback");
                assert!(e.decks[1].sync, "synced");
            }
        }
        assert!(started);
        assert!(
            (e.decks[1].effective_bpm() - 120.0).abs() < 0.01,
            "at A's tempo"
        );
        assert_eq!(sh.decks[0].fader.get(), 0.9);
        assert_eq!(sh.decks[1].fader.get(), 0.2);
        assert_eq!(sh.decks[1].eq[0].get(), 0.5);
        assert_eq!(sh.mixer.crossfader.get(), -0.3);
        assert!(sh.decks[0].auto_neutral() && sh.decks[1].auto_neutral());
        assert_eq!(sh.automix.phase.get(), phase::IDLE);
        // Disarm cancels a waiting start.
        let (mut e, mut tx, sh) = automix_pair(120.0);
        tx.push(Command::StartAtBeat {
            deck: 1,
            reference: 0,
            beat: 16.0,
            sync: true,
        })
        .unwrap();
        e.process(&mut out, 2);
        assert!(sh.deck_status[1].armed.get());
        tx.push(Command::Disarm(1)).unwrap();
        for _ in 0..1_000 {
            e.process(&mut out, 2);
        }
        assert!(!e.decks[1].playing && !sh.deck_status[1].armed.get());
    }

    #[test]
    fn brake_length_in_beats_follows_the_tempo() {
        let (mut e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 120.0, true);
        sh.mixer.brake_len.set(2.0);
        sh.mixer.brake_in_beats.set(true);
        let mut out = vec![0.0f32; 2 * 128];
        e.process(&mut out, 2);
        tx.push(Command::Brake {
            deck: 0,
            spinback: false,
        })
        .unwrap();
        let mut blocks = 0;
        while e.decks[0].playing && blocks < 2_000 {
            e.process(&mut out, 2);
            blocks += 1;
        }
        // 2 beats at 120 BPM = 1 s = 375 blocks of 128 frames.
        assert!((blocks - 375i32).abs() <= 1, "{blocks} blocks");
        assert!(sh.deck_status[0].braking.get() || !e.decks[0].playing);
    }

    /// Two decks, one with a tempo change, coupled by SYNC (the variable
    /// one leads when `variable_leads`). Returns (largest click distance in
    /// the last 10 s, largest click distance from 12–24 s around the marker,
    /// largest relative change of the follower's advance per block).
    fn variable_sync(variable_leads: bool, keylock: bool) -> (f64, f64, f64) {
        let (mut e, mut tx, sh) = setup();
        let secs = 240.0;
        let (vt, vg) = tempo_change_track(1, secs);
        let ct = click_track(2, 100.0, secs);
        let (v, c) = if variable_leads { (0, 1) } else { (1, 0) };
        let follower = 1;
        for (d, track, grid) in [
            (v, vt, Arc::new(vg)),
            (
                c,
                ct,
                Arc::new(analysis::grid::BeatGrid::constant(100.0, 0.0)),
            ),
        ] {
            tx.push(Command::Load {
                deck: d,
                track,
                grid,
                cue_point: 0.0,
                hot_cues: [None; HOT_CUES],
                start_at: 0.0,
                play: true,
            })
            .unwrap();
            sh.decks[d].keylock.set(keylock);
            sh.decks[d].pitch_range.set(0.5);
        }
        tx.push(Command::SetSync {
            deck: follower,
            on: true,
        })
        .unwrap();
        let block = 256usize;
        let mut out = vec![0.0f32; 2 * block];
        let total = (180.0 * 48_000.0) as usize;
        let mut onsets: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        let mut last = [-1e9f64; 2];
        let mut frame = 0usize;
        let mut prev_pos = 0.0;
        let mut prev_step = 0.0f64;
        let mut worst_step = 0.0f64;
        while frame < total {
            e.process(&mut out, 2);
            for d in 0..2 {
                for (i, f) in e.deck_buf[d][..block].iter().enumerate() {
                    let t = (frame + i) as f64 / 48_000.0;
                    if f[0].abs() > 0.1 && t - last[d] > 0.2 {
                        onsets[d].push(t);
                        last[d] = t;
                    }
                }
            }
            let pos = e.decks[follower].pos;
            let step = pos - prev_pos;
            if frame > 10 * block && prev_step > 0.0 {
                worst_step = worst_step.max((step / prev_step - 1.0).abs());
            }
            prev_pos = pos;
            prev_step = step;
            frame += block;
        }
        let dist = |from: f64, to: f64| {
            onsets[0]
                .iter()
                .filter(|t| **t > from && **t < to)
                .map(|a| {
                    onsets[1]
                        .iter()
                        .map(|b| (a - b).abs())
                        .fold(f64::MAX, f64::min)
                        * 1000.0
                })
                .fold(0.0, f64::max)
        };
        (dist(170.0, 180.0), dist(12.0, 24.0), worst_step)
    }

    #[test]
    fn sync_follows_a_variable_grid_across_its_marker() {
        for (variable_leads, keylock) in [(true, false), (false, false), (true, true)] {
            let (end, marker, step) = variable_sync(variable_leads, keylock);
            eprintln!(
                "variable grid {} (keylock {keylock}): drift after 3 min {end:.3} ms, around the marker {marker:.3} ms, largest tempo step per block {:.2} %",
                if variable_leads { "leads" } else { "follows" },
                step * 100.0
            );
            assert!(end < 5.0, "drift {end} ms");
            assert!(marker < 5.0, "at the marker {marker} ms");
            // 120 → 124 BPM is a 3.3 % tempo change: it may happen, but no
            // jump of the position (a seek would be far larger).
            assert!(step < 0.05, "follower jumped: {:.1} %", step * 100.0);
        }
    }

    #[test]
    fn synced_clicks_stay_together_for_three_minutes() {
        let base = DriftCase {
            sync: true,
            keylock: false,
            hq: true,
            key_shift: 0.0,
            tempo_change: false,
        };
        let cases = [
            ("SYNC, keylock off", base),
            (
                "SYNC, keylock Signalsmith",
                DriftCase {
                    keylock: true,
                    ..base
                },
            ),
            (
                "SYNC, keylock simple shifter",
                DriftCase {
                    keylock: true,
                    hq: false,
                    ..base
                },
            ),
            (
                "SYNC, Signalsmith + key shift +2",
                DriftCase {
                    keylock: true,
                    key_shift: 2.0,
                    ..base
                },
            ),
            (
                "SYNC, tempo change during playback",
                DriftCase {
                    tempo_change: true,
                    ..base
                },
            ),
            (
                "SYNC, Signalsmith + tempo change",
                DriftCase {
                    keylock: true,
                    tempo_change: true,
                    ..base
                },
            ),
            (
                "fader, keylock off",
                DriftCase {
                    sync: false,
                    ..base
                },
            ),
            (
                "fader, keylock Signalsmith",
                DriftCase {
                    sync: false,
                    keylock: true,
                    ..base
                },
            ),
            (
                "fader, simple shifter + key shift -3",
                DriftCase {
                    sync: false,
                    keylock: true,
                    hq: false,
                    key_shift: -3.0,
                    ..base
                },
            ),
            (
                "fader, tempo change during playback",
                DriftCase {
                    sync: false,
                    tempo_change: true,
                    ..base
                },
            ),
        ];
        // The cases are independent engines: run them in parallel.
        let results: Vec<(&str, f64)> = std::thread::scope(|s| {
            let handles: Vec<_> = cases
                .iter()
                .map(|(name, c)| (*name, s.spawn(move || drift_ms(*c))))
                .collect();
            handles
                .into_iter()
                .map(|(n, h)| (n, h.join().expect("drift case panicked")))
                .collect()
        });
        for (name, ms) in results {
            eprintln!("drift after 3 min, {name}: {ms:.3} ms");
            assert!(ms < 5.0, "{name}: {ms:.2} ms");
        }
    }

    #[test]
    fn plays_and_meters() {
        let (mut e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 120.0, true);
        let mut out = vec![0.0f32; 2 * 4800];
        e.process(&mut out, 2);
        assert!(sh.deck_status[0].playing.get());
        assert!(sh.deck_status[0].position.get() > 0.09);
        assert!(sh.deck_status[0].peak[0].get() > 0.1);
        assert!(out.iter().any(|v| v.abs() > 0.05));
    }

    #[test]
    fn crossfader_cuts_deck_a() {
        let (mut e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 120.0, true);
        sh.mixer.crossfader.set(1.0); // full B
        let mut out = vec![0.0f32; 2 * 9600];
        e.process(&mut out, 2);
        e.process(&mut out, 2);
        assert!(out.iter().all(|v| v.abs() < 1e-3));
    }

    #[test]
    fn sync_matches_tempo_and_phase() {
        let (mut e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 128.0, true);
        load(&mut tx, 1, 2, 120.0, true);
        let mut out = vec![0.0f32; 2 * 4800];
        e.process(&mut out, 2);
        tx.push(Command::SetSync { deck: 1, on: true }).unwrap();
        e.process(&mut out, 2);
        let a = sh.deck_status[0].bpm.get();
        let b = sh.deck_status[1].bpm.get();
        assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        let pa = sh.deck_status[0].beat_phase.get();
        let pb = sh.deck_status[1].beat_phase.get();
        let d = (pa - pb).abs().min(1.0 - (pa - pb).abs());
        assert!(d < 0.01, "phase {pa} vs {pb}");
        // Leader tempo change propagates.
        sh.decks[0].pitch.set(0.5); // +4 %
        e.process(&mut out, 2);
        let a = sh.deck_status[0].bpm.get();
        let b = sh.deck_status[1].bpm.get();
        assert!((a - 128.0 * 1.04).abs() < 1e-6);
        assert!((a - b).abs() < 1e-6);
    }

    fn phase_gap(sh: &Shared) -> f32 {
        let pa = sh.deck_status[0].beat_phase.get();
        let pb = sh.deck_status[1].beat_phase.get();
        (pa - pb).abs().min(1.0 - (pa - pb).abs())
    }

    fn synced_pair() -> (EngineCore, Producer<Command>, Arc<Shared>, Vec<f32>) {
        let (mut e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 128.0, true);
        load(&mut tx, 1, 2, 120.0, true);
        let mut out = vec![0.0f32; 2 * 4800];
        e.process(&mut out, 2);
        tx.push(Command::SetSync { deck: 1, on: true }).unwrap();
        e.process(&mut out, 2);
        assert!(phase_gap(&sh) < 0.01);
        (e, tx, sh, out)
    }

    fn bpm(sh: &Shared, d: usize) -> f64 {
        sh.deck_status[d].bpm.get()
    }

    #[test]
    fn three_synced_decks_and_master_changes() {
        let (mut e, mut tx, sh) = setup();
        let mut out = vec![0.0f32; 2 * 4800];
        // A starts first (master), then B and C join with SYNC.
        load(&mut tx, 0, 1, 128.0, true);
        e.process(&mut out, 2);
        load(&mut tx, 1, 2, 120.0, true);
        load(&mut tx, 2, 3, 125.0, true);
        e.process(&mut out, 2);
        tx.push(Command::SetSync { deck: 1, on: true }).unwrap();
        tx.push(Command::SetSync { deck: 2, on: true }).unwrap();
        e.process(&mut out, 2);
        for d in [1, 2] {
            assert!(
                (bpm(&sh, d) - 128.0).abs() < 1e-6,
                "deck {d}: {}",
                bpm(&sh, d)
            );
        }
        assert_eq!(e.leader, Some(0));
        // Chosen master: C. The group keeps playing at 128 BPM, no jump.
        let pos_b = sh.deck_status[1].position.get();
        tx.push(Command::SetMaster(Some(2))).unwrap();
        e.process(&mut out, 2);
        assert_eq!(e.leader, Some(2));
        for d in [0, 1, 2] {
            assert!(
                (bpm(&sh, d) - 128.0).abs() < 0.01,
                "deck {d}: {}",
                bpm(&sh, d)
            );
        }
        let moved = sh.deck_status[1].position.get() - pos_b;
        // B plays at 128/120: 0.1 s of output = 0.1067 s of track, no jump.
        let expect = 0.1 * 128.0 / 120.0;
        assert!(
            (moved - expect).abs() < 0.002,
            "follower moved {moved} s, expected {expect}"
        );
        // Master C stops: the playing deck started first (A) takes over.
        tx.push(Command::SetMaster(None)).unwrap();
        tx.push(Command::Pause(2)).unwrap();
        e.process(&mut out, 2);
        assert_eq!(e.leader, Some(0));
        assert!((bpm(&sh, 1) - bpm(&sh, 0)).abs() < 1e-6);
        // A stops too: B (started before C) leads, tempo unchanged.
        let before = bpm(&sh, 1);
        tx.push(Command::Pause(0)).unwrap();
        e.process(&mut out, 2);
        assert_eq!(e.leader, Some(1));
        assert!(
            (bpm(&sh, 1) - before).abs() < 0.01,
            "{before} → {}",
            bpm(&sh, 1)
        );
    }

    #[test]
    fn four_decks_on_the_crossfader() {
        let (mut e, mut tx, sh) = setup();
        let mut out = vec![0.0f32; 2 * 4800];
        // Only C plays (left side by default): silent with the fader on B.
        load(&mut tx, 2, 3, 120.0, true);
        sh.mixer.crossfader.set(1.0);
        e.process(&mut out, 2);
        e.process(&mut out, 2);
        assert!(
            out.iter().all(|v| v.abs() < 1e-3),
            "C should be on the left"
        );
        // D (right side) is audible there.
        load(&mut tx, 3, 4, 120.0, true);
        e.process(&mut out, 2);
        e.process(&mut out, 2);
        assert!(
            out.iter().any(|v| v.abs() > 0.05),
            "D should be on the right"
        );
        // Switch C to THRU: audible regardless of the crossfader.
        tx.push(Command::Pause(3)).unwrap();
        sh.decks[2]
            .xfader_assign
            .set(crate::params::XfaderAssign::Thru as u32);
        e.process(&mut out, 2);
        e.process(&mut out, 2);
        assert!(out.iter().any(|v| v.abs() > 0.05), "C on THRU");
    }

    #[test]
    fn follower_regrid_realigns_once() {
        let (mut e, mut tx, sh, mut out) = synced_pair();
        // Wrong track id: ignored.
        tx.push(Command::SetBeatgrid {
            deck: 1,
            track_id: 99,
            grid: Arc::new(analysis::grid::BeatGrid::constant(90.0, 0.3)),
        })
        .unwrap();
        e.process(&mut out, 2);
        assert!((sh.deck_status[1].bpm.get() - 128.0).abs() < 1e-6);
        // Corrected grid on the follower (new tempo + shifted downbeat).
        tx.push(Command::SetBeatgrid {
            deck: 1,
            track_id: 2,
            grid: Arc::new(analysis::grid::BeatGrid::constant(121.0, 0.137)),
        })
        .unwrap();
        e.process(&mut out, 2);
        assert!((sh.deck_status[0].bpm.get() - sh.deck_status[1].bpm.get()).abs() < 1e-6);
        assert!(
            phase_gap(&sh) < 0.01,
            "follower not realigned: {}",
            phase_gap(&sh)
        );
        // Stays aligned afterwards without further corrections.
        for _ in 0..5 {
            e.process(&mut out, 2);
        }
        assert!(phase_gap(&sh) < 0.01);
        assert!(sh.deck_status[1].playing.get());
    }

    #[test]
    fn leader_regrid_realigns_followers() {
        let (mut e, mut tx, sh, mut out) = synced_pair();
        // Shift the leader's downbeat by a quarter beat and nudge its tempo.
        let quarter = 0.25 * 60.0 / 128.0;
        tx.push(Command::SetBeatgrid {
            deck: 0,
            track_id: 1,
            grid: Arc::new(analysis::grid::BeatGrid::constant(128.4, quarter)),
        })
        .unwrap();
        e.process(&mut out, 2);
        assert!((sh.deck_status[0].bpm.get() - sh.deck_status[1].bpm.get()).abs() < 1e-6);
        assert!(
            phase_gap(&sh) < 0.01,
            "follower not realigned: {}",
            phase_gap(&sh)
        );
        for _ in 0..5 {
            e.process(&mut out, 2);
        }
        assert!(phase_gap(&sh) < 0.01);
    }

    #[test]
    fn pfl_goes_to_cue_channels_only() {
        let (mut e, mut tx, sh) = setup();
        load(&mut tx, 0, 1, 120.0, true);
        sh.decks[0].fader.set(0.0);
        sh.decks[0].pfl.set(true);
        sh.mixer.cue_channel.set(2);
        let mut out = vec![0.0f32; 4 * 9600];
        e.process(&mut out, 4);
        e.process(&mut out, 4);
        let master: f32 = out.chunks(4).map(|f| f[0].abs() + f[1].abs()).sum();
        let cue: f32 = out.chunks(4).map(|f| f[2].abs() + f[3].abs()).sum();
        assert!(master < 1e-3, "master {master}");
        assert!(cue > 1.0, "cue {cue}");
    }

    #[test]
    fn library_preview_is_on_the_headphones_never_on_the_master() {
        let (mut e, mut tx, sh) = setup();
        sh.mixer.cue_channel.set(2);
        sh.mixer.cue_mix.set(0.0);
        let buf = Arc::new(crate::preview::PreviewBuffer {
            track: 5,
            samples: (0..96_000)
                .flat_map(|i| {
                    let v = (i as f32 * 0.05).sin() * 0.5;
                    [v, v]
                })
                .collect(),
            rate: 44_100,
            offset_secs: 60.0,
        });
        assert!(tx.push(Command::PreviewPlay(buf)).is_ok());
        let mut out = vec![0.0f32; 4 * 9600];
        e.process(&mut out, 4);
        let master: f32 = out.chunks(4).map(|f| f[0].abs() + f[1].abs()).sum();
        let cue: f32 = out.chunks(4).map(|f| f[2].abs() + f[3].abs()).sum();
        assert!(master < 1e-6, "master {master}");
        assert!(cue > 1.0, "cue {cue}");
        assert!(sh.preview.playing.get());
        assert!(sh.preview.pos_secs.get() > 60.1);
        assert!(tx.push(Command::PreviewStop).is_ok());
        e.process(&mut out, 4);
        assert!(!sh.preview.playing.get());
    }

    #[test]
    fn sampler_loads_through_the_queue_and_plays_past_the_crossfader() {
        use crate::sampler::SampleBuffer;
        let shared = Arc::new(Shared::new());
        let (mut tx, rx) = rtrb::RingBuffer::new(64);
        let (gtx, mut grx) = rtrb::RingBuffer::new(8);
        let mut e = EngineCore::new(shared.clone(), 48_000, rx, gtx, None);
        let tone = |id| {
            Arc::new(SampleBuffer {
                id,
                samples: (0..9_600)
                    .flat_map(|i| {
                        let v = (i as f32 * 0.05).sin() * 0.5;
                        [v, v]
                    })
                    .collect(),
            })
        };
        tx.push(Command::SamplerLoad {
            slot: 3,
            buffer: Some(tone(1)),
        })
        .unwrap();
        tx.push(Command::SamplerLoad {
            slot: 3,
            buffer: Some(tone(2)),
        })
        .unwrap();
        // Crossfader fully to B: the sampler is not on the crossfader.
        shared.mixer.crossfader.set(1.0);
        tx.push(Command::SamplerTrigger(3)).unwrap();
        let mut out = vec![0.0f32; 2 * 2_048];
        e.process(&mut out, 2);
        assert!(out.iter().any(|v| v.abs() > 0.05), "sampler not audible");
        assert!(shared.sampler_status.slots[3].playing.get());
        assert!(shared.sampler_status.slots[3].loaded.get());
        // The first buffer came back to be freed outside the audio thread.
        match grx.pop().expect("old sample returned") {
            Garbage::Sample(s) => assert_eq!(s.id, 1),
            _ => panic!("expected a sample"),
        }
        tx.push(Command::SamplerStopAll).unwrap();
        e.process(&mut out, 2);
        e.process(&mut out, 2);
        assert!(!shared.sampler_status.slots[3].playing.get());
    }

    #[test]
    fn replaced_tracks_are_returned_not_freed() {
        let shared = Arc::new(Shared::new());
        let (mut tx, rx) = rtrb::RingBuffer::new(64);
        let (gtx, mut grx) = rtrb::RingBuffer::new(8);
        let mut e = EngineCore::new(shared, 48_000, rx, gtx, None);
        load(&mut tx, 0, 1, 120.0, false);
        load(&mut tx, 0, 2, 120.0, false);
        let mut out = vec![0.0f32; 256];
        e.process(&mut out, 2);
        // The old track and the old grids come back (nothing freed here).
        let mut track = None;
        let mut grids = 0;
        while let Ok(g) = grx.pop() {
            match g {
                Garbage::Track(t) => track = Some(t.id),
                Garbage::Grid(_) => grids += 1,
                _ => panic!("unexpected garbage"),
            }
        }
        assert_eq!(track, Some(1), "old track returned");
        assert_eq!(grids, 2, "both replaced grids returned");
    }
}

#[cfg(test)]
mod vinyl_tests {
    use super::*;
    use crate::HOT_CUES;

    #[test]
    fn vinyl_controls_speed_and_direction() {
        let shared = Arc::new(Shared::new());
        let (mut tx, rx) = rtrb::RingBuffer::new(64);
        let (gtx, _grx) = rtrb::RingBuffer::new(8);
        let mut e = EngineCore::new(shared.clone(), 48_000, rx, gtx, None);
        let s: Vec<f32> = (0..48_000 * 20 * 2)
            .map(|i| ((i / 2) as f32 * 0.02).sin())
            .collect();
        tx.push(Command::Load {
            deck: 0,
            track: Arc::new(TrackBuffer::new(1, s, 48_000)),
            grid: Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 10.0,
            play: false,
        })
        .unwrap();
        let p = &shared.decks[0];
        p.vinyl.set(true);
        let mut out = vec![0.0f32; 2 * 4800];
        // Forward at normal speed: +0.1 s.
        p.vinyl_speed.set(1.0);
        e.process(&mut out, 2);
        let a = shared.deck_status[0].position.get();
        assert!((a - 10.1).abs() < 0.01, "{a}");
        assert!(shared.deck_status[0].playing.get());
        // Backwards at double speed: −0.2 s.
        p.vinyl_speed.set(-2.0);
        e.process(&mut out, 2);
        let b = shared.deck_status[0].position.get();
        assert!((b - 9.9).abs() < 0.01, "{b}");
        // Needle lifted: stops.
        p.vinyl_speed.set(0.0);
        e.process(&mut out, 2);
        assert!(!shared.deck_status[0].playing.get());
    }
}

#[cfg(test)]
mod stem_tests {
    use super::*;
    use crate::HOT_CUES;

    #[test]
    fn stems_mute_and_unity_restore_original() {
        let shared = Arc::new(Shared::new());
        let (mut tx, rx) = rtrb::RingBuffer::new(64);
        let (gtx, mut grx) = rtrb::RingBuffer::new(8);
        let mut e = EngineCore::new(shared.clone(), 48_000, rx, gtx, None);
        let n = 48_000 * 2;
        // Original = vocals (0.25) + drums (0.25), constant DC-free square.
        let vox: Vec<i16> = (0..n * 2)
            .map(|i| if (i / 2) % 100 < 50 { 2048 } else { -2048 })
            .collect();
        let drums = vox.clone();
        let orig: Vec<f32> = vox.iter().map(|v| 2.0 * *v as f32 / 32_768.0).collect();
        tx.push(Command::Load {
            deck: 0,
            track: Arc::new(TrackBuffer::new(5, orig, 48_000)),
            grid: Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 0.5,
            play: true,
        })
        .unwrap();
        tx.push(Command::SetStems {
            deck: 0,
            stems: Arc::new(StemBuffers {
                track_id: 5,
                vocals: vox,
                drums,
                bass: vec![0; n * 2],
            }),
        })
        .unwrap();
        let mut out = vec![0.0f32; 2 * 4800];
        e.process(&mut out, 2);
        assert!(shared.deck_status[0].stems_ready.get());
        // RMS (linear; peaks would be skewed by filter overshoot).
        let peak = |o: &[f32]| (o.iter().map(|v| v * v).sum::<f32>() / o.len() as f32).sqrt();
        let full = peak(&out);
        // Mute vocals and melody → only drums (half the level) remain.
        shared.decks[0].stems[0].set(0.0);
        shared.decks[0].stems[3].set(0.0);
        e.process(&mut out, 2);
        e.process(&mut out, 2);
        let half = peak(&out);
        assert!((half / full - 0.5).abs() < 0.05, "{half} vs {full}");
        // Stems for another track are rejected and handed back for freeing.
        tx.push(Command::SetStems {
            deck: 0,
            stems: Arc::new(StemBuffers {
                track_id: 99,
                vocals: vec![],
                drums: vec![],
                bass: vec![],
            }),
        })
        .unwrap();
        e.process(&mut out, 2);
        let mut stems = false;
        while let Ok(g) = grx.pop() {
            stems |= matches!(g, Garbage::Stems(_));
        }
        assert!(stems, "replaced stems returned");
    }
}

#[cfg(test)]
mod deck_cost {
    //! CPU of 2 vs 4 decks:
    //! `cargo test --release -p core-audio deck_cost -- --ignored --nocapture`
    use super::*;
    use crate::track::StemBuffers;
    use crate::HOT_CUES;

    fn engine() -> (EngineCore, Producer<Command>, Arc<Shared>) {
        let shared = Arc::new(Shared::new());
        let (tx, rx) = rtrb::RingBuffer::new(256);
        let (gtx, _grx) = rtrb::RingBuffer::new(64);
        (
            EngineCore::new(shared.clone(), 48_000, rx, gtx, None),
            tx,
            shared,
        )
    }

    fn load(tx: &mut Producer<Command>, d: usize, stems: bool) {
        let n = 48_000 * 40;
        let s: Vec<f32> = (0..n * 2)
            .map(|i| ((i / 2) as f32 * 0.02).sin() * 0.3)
            .collect();
        let id = d as u64 + 1;
        tx.push(Command::Load {
            deck: d,
            track: Arc::new(TrackBuffer::new(id, s, 48_000)),
            grid: Arc::new(analysis::grid::BeatGrid::constant(124.0, 0.0)),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 0.0,
            play: true,
        })
        .unwrap();
        if stems {
            let v: Vec<i16> = (0..n * 2)
                .map(|i| ((i as f32 * 0.01).sin() * 3000.0) as i16)
                .collect();
            tx.push(Command::SetStems {
                deck: d,
                stems: Arc::new(StemBuffers {
                    track_id: id,
                    vocals: v.clone(),
                    drums: v.clone(),
                    bass: v,
                }),
            })
            .unwrap();
        }
    }

    fn time(e: &mut EngineCore, secs: usize) -> f64 {
        let mut out = vec![0.0f32; 2 * 512];
        let t0 = std::time::Instant::now();
        for _ in 0..(secs * 48_000 / 512) {
            e.process(&mut out, 2);
        }
        t0.elapsed().as_secs_f64() / secs as f64 * 100.0
    }

    #[test]
    #[ignore]
    fn measure() {
        let secs = 20;
        let (mut e, mut tx, _) = engine();
        for d in 0..2 {
            load(&mut tx, d, false);
        }
        let two = time(&mut e, secs);
        let (mut e, mut tx, _) = engine();
        for d in 0..4 {
            load(&mut tx, d, false);
        }
        let four = time(&mut e, secs);
        let (mut e, mut tx, sh) = engine();
        for (d, p) in sh.decks.iter().enumerate().take(4) {
            load(&mut tx, d, true);
            p.stems[0].set(0.7);
            p.key_shift.set(1.0);
        }
        let heavy = time(&mut e, secs);
        eprintln!(
            "engine CPU (one core): 2 decks playing + 2 empty {two:.2} %, 4 decks playing {four:.2} %, 4 decks with stems + key shift (Signalsmith) {heavy:.2} %"
        );
    }

    /// CPU cost of the channel effects with four playing decks:
    /// `cargo test --release -p core-audio channel_fx_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn channel_fx_cost() {
        use crate::color_fx::ChannelFx;
        let secs = 10;
        let mut line = String::new();
        let mut base = 0.0;
        for kind in ChannelFx::ALL {
            let (mut e, mut tx, sh) = engine();
            for (d, p) in sh.decks.iter().enumerate().take(4) {
                load(&mut tx, d, false);
                p.filter.set(if d % 2 == 0 { -0.6 } else { 0.6 });
            }
            sh.mixer.channel_fx.set(kind as u32);
            let pct = time(&mut e, secs);
            if kind == ChannelFx::Filter {
                base = pct;
            }
            line.push_str(&format!(
                "{}: {pct:.2} % (+{:.2}), ",
                kind.name(),
                pct - base
            ));
        }
        eprintln!("4 decks, knob at ±0.6 on every channel (one core): {line}");
    }
}
