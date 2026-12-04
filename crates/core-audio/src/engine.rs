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
    sampler: Sampler,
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
            sampler: Sampler::new(sample_rate),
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
        let Some(l) = self.leader else { return };
        if l == deck || self.decks[deck].bpm <= 0.0 || self.decks[l].bpm <= 0.0 {
            return;
        }
        let target = self.decks[l].effective_bpm() / self.decks[deck].bpm;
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
        match cmd {
            Command::Load {
                deck,
                track,
                bpm,
                grid_offset,
                cue_point,
                hot_cues,
                start_at,
                play,
            } => {
                if deck < NUM_DECKS {
                    let old = self.decks[deck].load(
                        track,
                        bpm,
                        grid_offset,
                        cue_point,
                        hot_cues,
                        start_at,
                        play,
                    );
                    self.discard(old);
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
            Command::SampleCaptureStart { source, beats } => {
                self.capture.start(source, beats, q);
                self.shared.sampler_status.rec_overflow.set(false);
            }
            Command::SampleCaptureStop => self.capture.stop(&self.shared.sampler_status),
            Command::SetBeatgrid {
                deck,
                track_id,
                bpm,
                grid_offset,
            } => {
                if deck < NUM_DECKS && self.decks[deck].set_beatgrid(track_id, bpm, grid_offset) {
                    self.regrid_sync(deck);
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

    fn render_block(&mut self, n: usize) {
        let sh = Arc::clone(&self.shared);
        let mixer = &sh.mixer;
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
                self.follow(d, false);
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
        // Decks → channel strips.
        for d in 0..NUM_DECKS {
            let p = &sh.decks[d];
            // Vinyl control: the turntable alone sets the speed (no bend).
            let rate = if p.vinyl.get() {
                self.decks[d].tempo
            } else {
                self.decks[d].tempo + p.bend.get() as f64
            };
            let buf = &mut self.deck_buf[d][..n];
            let hq = sh.mixer.keylock_hq.get();
            self.decks[d].render(buf, p, rate, hq, &sh.fx[..], d);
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
            let fader_target = channel_fader_gain(p.fader.get()) * xf;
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
            bpm,
            grid_offset: 0.0,
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: 0.0,
            play,
        })
        .unwrap();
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
            bpm: 90.0,
            grid_offset: 0.3,
        })
        .unwrap();
        e.process(&mut out, 2);
        assert!((sh.deck_status[1].bpm.get() - 128.0).abs() < 1e-6);
        // Corrected grid on the follower (new tempo + shifted downbeat).
        tx.push(Command::SetBeatgrid {
            deck: 1,
            track_id: 2,
            bpm: 121.0,
            grid_offset: 0.137,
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
            bpm: 128.4,
            grid_offset: quarter,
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
        let old = grx.pop().expect("old track returned");
        match old {
            Garbage::Track(t) => assert_eq!(t.id, 1),
            _ => panic!("expected a track"),
        }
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
            bpm: 120.0,
            grid_offset: 0.0,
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
            bpm: 120.0,
            grid_offset: 0.0,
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
        assert!(matches!(grx.pop(), Ok(Garbage::Stems(_))));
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
            bpm: 124.0,
            grid_offset: 0.0,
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
}
