//! Real-time check: the audio callback must not allocate or free memory.
//!
//! A counting global allocator records every allocation, reallocation and
//! free made on the thread while it is "armed". The test then runs the
//! engine like the audio driver does – four decks with stems, key shift and
//! high-quality keylock, effects (also on single stems), the sampler with a
//! synced loop, a sample recording, master recording and a running Automix
//! transition with echo-out and tempo return, a deck with a variable beatgrid
//! (several tempo markers, synced) and a grid replaced while playing, a jog
//! scratch with spin-up, slip with loop roll, censor, reverse and a held hot
//! cue, brake and spinback, every channel effect, EQ models switched while
//! playing – and expects zero.
//!
//! Note: memory taken by C/C++ code (Signalsmith Stretch) does not go through
//! Rust's allocator; the stretcher only allocates when it is created.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use core_audio::automix::{phase, AutoPlan, TransitionKind};
use core_audio::engine::EngineCore;
use core_audio::fx::FxKind;
use core_audio::params::SampleMode;
use core_audio::sampler::SampleBuffer;
use core_audio::track::StemBuffers;
use core_audio::{Command, Shared, TrackBuffer, HOT_CUES};

struct Counting;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
}
static EVENTS: AtomicUsize = AtomicUsize::new(0);

fn note() {
    if ARMED.try_with(|a| a.get()).unwrap_or(false) {
        EVENTS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        note();
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

const SR: u32 = 48_000;

/// A grid whose tempo changes every 8 s around `bpm`.
fn variable_grid(bpm: f64) -> analysis::grid::BeatGrid {
    let mut g = analysis::grid::BeatGrid::constant(bpm, 0.0);
    for (k, t) in [8.0, 16.0, 24.0].iter().enumerate() {
        g = g
            .with_marker_at(*t)
            .with_bpm_at(bpm * (1.0 + 0.01 * (k as f64 + 1.0)), t + 1.0);
    }
    assert!(g.is_variable());
    g
}

fn track(id: u64, secs: f64, hz: f32) -> Arc<TrackBuffer> {
    let n = (secs * SR as f64) as usize;
    let s: Vec<f32> = (0..n * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SR as f32;
            // A tone plus a click on every beat (120 BPM).
            let click = if (t % 0.5) < 0.01 { 0.6 } else { 0.0 };
            (std::f32::consts::TAU * hz * t).sin() * 0.3 + click
        })
        .collect();
    Arc::new(TrackBuffer::new(id, s, SR))
}

fn stems(id: u64, frames: usize) -> Arc<StemBuffers> {
    let v: Vec<i16> = (0..frames * 2)
        .map(|i| ((i % 200) as i16 - 100) * 50)
        .collect();
    Arc::new(StemBuffers {
        track_id: id,
        vocals: v.clone(),
        drums: v.clone(),
        bass: v,
    })
}

#[test]
fn audio_callback_never_allocates() {
    // Self-check: the counter sees an allocation on an armed thread.
    ARMED.with(|a| a.set(true));
    let v = std::hint::black_box(vec![1u8; 64]);
    ARMED.with(|a| a.set(false));
    drop(v);
    assert!(EVENTS.load(Ordering::Relaxed) >= 1, "counter works");
    EVENTS.store(0, Ordering::Relaxed);

    let shared = Arc::new(Shared::new());
    let (mut tx, rx) = rtrb::RingBuffer::<Command>::new(256);
    let (gtx, mut grx) = rtrb::RingBuffer::new(64);
    let (rtx, mut rrx) = rtrb::RingBuffer::<f32>::new(SR as usize * 4);
    let (ctx, mut crx) = rtrb::RingBuffer::<f32>::new(SR as usize * 4);
    let mut core = EngineCore::new(shared.clone(), SR, rx, gtx, Some(rtx));
    core.set_capture(ctx);
    // The sandbox (switched on and off while everything runs).
    let (_, none) = rtrb::RingBuffer::new(1);
    let (sgtx, mut sgrx) = rtrb::RingBuffer::new(256);
    core.attach_sandbox(
        EngineCore::new(shared.clone(), SR, none, sgtx, None),
        Arc::new(Shared::with_epoch(shared.epoch)),
    );

    // Everything allocated up front (GUI side).
    let bpms = [120.0, 124.0, 120.0, 118.0];
    for (d, bpm) in bpms.iter().enumerate() {
        let t = track(d as u64 + 1, 60.0, 220.0 * (d + 1) as f32);
        let frames = t.frames();
        tx.push(Command::Load {
            deck: d,
            track: t,
            grid: Arc::new(if d == 2 {
                // Deck C: variable grid (tempo markers every 8 s), synced.
                variable_grid(*bpm)
            } else {
                analysis::grid::BeatGrid::constant(*bpm, 0.0)
            }),
            cue_point: 0.0,
            hot_cues: [None; HOT_CUES],
            start_at: if d == 1 { 2.0 * 60.0 / bpm } else { 0.0 },
            play: d != 1,
        })
        .unwrap();
        tx.push(Command::SetStems {
            deck: d,
            stems: stems(d as u64 + 1, frames),
        })
        .unwrap();
        let p = &shared.decks[d];
        p.keylock.set(true);
        p.key_shift.set(if d % 2 == 0 { 2.0 } else { -1.0 });
        p.stems[0].set(0.4);
        p.stem_filter[2].set(0.5);
    }
    tx.push(Command::SetSync { deck: 2, on: true }).unwrap();
    tx.push(Command::SetSync { deck: 3, on: true }).unwrap();
    // FX 1: echo on deck D, FX 2: reverb on the vocals of deck C.
    shared.fx[0].kind.set(FxKind::Echo as u32);
    shared.fx[0].assign.set(1 << 3);
    shared.fx[0].enabled.set(true);
    shared.fx[1].kind.set(FxKind::Reverb as u32);
    shared.fx[1].assign.set(1 << 2);
    shared.fx[1].stem_mask.set(1 << (4 * 2));
    shared.fx[1].enabled.set(true);
    // Sampler: a synced loop and a one-shot.
    let sample = Arc::new(SampleBuffer {
        id: 9,
        samples: (0..SR as usize * 4)
            .map(|i| ((i % 100) as f32 - 50.0) * 0.004)
            .collect(),
    });
    shared.sampler.slots[0].mode.set(SampleMode::Loop as u32);
    shared.sampler.slots[0].sync.set(true);
    shared.sampler.slots[0].beats.set(4.0);
    tx.push(Command::SamplerLoad {
        slot: 0,
        buffer: Some(sample.clone()),
    })
    .unwrap();
    tx.push(Command::SamplerLoad {
        slot: 1,
        buffer: Some(sample),
    })
    .unwrap();
    tx.push(Command::SamplerTrigger(0)).unwrap();
    tx.push(Command::SamplerTrigger(1)).unwrap();
    // Sample recording (4 beats of the master) and master recording.
    tx.push(Command::SampleCaptureStart {
        source: core_audio::capture::source::MASTER,
        beats: 4.0,
    })
    .unwrap();
    shared.master.recording.set(true);
    // Automix: deck B starts on beat 8 of deck A, EQ swap over 16 beats,
    // echo-out, tempo back over 16 beats.
    tx.push(Command::StartAtBeat {
        deck: 1,
        reference: 0,
        beat: 8.0,
        sync: true,
    })
    .unwrap();
    tx.push(Command::AutoPlan(AutoPlan {
        id: 1,
        outgoing: 0,
        incoming: 1,
        start_beat: 4.0,
        beats: 16.0,
        kind: TransitionKind::EqSwap,
        sync: true,
        tempo_return_beats: 16.0,
        echo_unit: Some(0),
    }))
    .unwrap();

    let mut out = vec![0.0f32; 256 * 2];
    let mut phases = Vec::with_capacity(8);
    let blocks = (30 * SR as usize) / 256;
    for b in 0..blocks {
        // Some transport actions on the way (pushed outside the callback).
        if b == 400 {
            tx.push(Command::AutoLoop {
                deck: 2,
                beats: 4.0,
            })
            .unwrap();
            tx.push(Command::HotCue { deck: 3, index: 0 }).unwrap();
        }
        if b == 900 {
            tx.push(Command::BeatJump {
                deck: 2,
                beats: 8.0,
            })
            .unwrap();
            tx.push(Command::ReloopExit(2)).unwrap();
            // A grid edit arrives while playing (the old grid goes back).
            tx.push(Command::SetBeatgrid {
                deck: 2,
                track_id: 3,
                grid: Arc::new(variable_grid(121.0)),
            })
            .unwrap();
        }
        // Jog: deck D is scratched back and forth for a while, then let go.
        let jog = &shared.decks[3];
        if (1200..1500).contains(&b) {
            jog.jog_touch.set(true);
            jog.jog_delta.add(if b % 40 < 20 { 0.004 } else { -0.006 });
        } else if b == 1500 {
            jog.jog_touch.set(false);
        }
        // Slip, loop roll, censor, reverse, hot cue held, brake, spinback.
        let cmd = match b {
            1600 => {
                shared.decks[2].slip.set(true);
                Some(Command::LoopRoll {
                    deck: 2,
                    beats: 0.25,
                    on: true,
                })
            }
            1700 => Some(Command::LoopRoll {
                deck: 2,
                beats: 0.25,
                on: false,
            }),
            1750 => Some(Command::Censor { deck: 3, on: true }),
            1850 => Some(Command::Censor { deck: 3, on: false }),
            1900 => Some(Command::Reverse { deck: 2, on: true }),
            2000 => Some(Command::Reverse { deck: 2, on: false }),
            2050 => Some(Command::HotCue { deck: 2, index: 1 }),
            2060 => Some(Command::HotCue { deck: 2, index: 1 }),
            2120 => Some(Command::HotCueUp { deck: 2, index: 1 }),
            2150 => Some(Command::Brake {
                deck: 3,
                spinback: true,
            }),
            2400 => Some(Command::Play(3)),
            2500 => Some(Command::Brake {
                deck: 3,
                spinback: false,
            }),
            _ => None,
        };
        if let Some(c) = cmd {
            tx.push(c).unwrap();
        }
        // Channel effects: every effect in turn on all knobs, then back to
        // the centre (echo/reverb tails ring out).
        if (2600..3800).contains(&b) && b % 200 == 0 {
            let k = ((b - 2600) / 200) as u32;
            shared.mixer.channel_fx.set(k);
            for (d, p) in shared.decks.iter().enumerate() {
                p.filter.set(if d % 2 == 0 { -0.7 } else { 0.7 });
            }
        } else if b == 3800 {
            for p in &shared.decks {
                p.filter.set(0.0);
            }
        }
        match b {
            // Network only: the master is not sent to the sound card.
            700 => shared.mixer.master_mute.set(true),
            1000 => shared.mixer.master_mute.set(false),
            1300 => tx.push(Command::Sandbox(true)).unwrap(),
            2200 => tx.push(Command::Sandbox(false)).unwrap(),
            2600 => tx.push(Command::Sandbox(true)).unwrap(),
            3000 => tx.push(Command::Sandbox(false)).unwrap(),
            _ => {}
        }
        // Master commands (Automix) while the sandbox is on: marker and
        // command go in together and reach the real core.
        let master = |tx: &mut rtrb::Producer<Command>, c: Command| {
            tx.push(Command::ToMaster).unwrap();
            tx.push(c).unwrap();
        };
        match b {
            1400 => master(
                &mut tx,
                Command::Seek {
                    deck: 3,
                    seconds: 5.0,
                },
            ),
            1500 => master(&mut tx, Command::Pause(3)),
            1600 => master(
                &mut tx,
                Command::StartAtBeat {
                    deck: 3,
                    reference: 2,
                    beat: 1.0e6,
                    sync: false,
                },
            ),
            1800 => master(&mut tx, Command::Disarm(3)),
            1900 => master(
                &mut tx,
                Command::Load {
                    deck: 3,
                    track: track(33, 20.0, 330.0),
                    grid: Arc::new(analysis::grid::BeatGrid::constant(118.0, 0.0)),
                    cue_point: 0.0,
                    hot_cues: [None; HOT_CUES],
                    start_at: 0.0,
                    play: true,
                },
            ),
            2100 => master(&mut tx, Command::Play(3)),
            _ => {}
        }
        // Library preview: started, replaced by another track, stopped.
        let preview = |id: u64| {
            Arc::new(core_audio::preview::PreviewBuffer {
                track: id,
                samples: vec![0.1; 44_100 * 2],
                rate: 44_100,
                offset_secs: 30.0,
            })
        };
        match b {
            500 => tx.push(Command::PreviewPlay(preview(1))).unwrap(),
            700 => tx.push(Command::PreviewPlay(preview(2))).unwrap(),
            1100 => tx.push(Command::PreviewStop).unwrap(),
            _ => {}
        }
        // EQ models switched while playing (classic, two bands, isolator).
        match b {
            4000 => shared.mixer.eq_model.set(1),
            4300 => shared.mixer.eq_model.set(2),
            4600 => shared.mixer.eq_model.set(0),
            _ => {}
        }
        ARMED.with(|a| a.set(true));
        core.process(&mut out, 2);
        ARMED.with(|a| a.set(false));
        // The GUI side drains the queues.
        while grx.pop().is_ok() {}
        while sgrx.pop().is_ok() {}
        while rrx.pop().is_ok() {}
        while crx.pop().is_ok() {}
        let ph = shared.automix.phase.get();
        if phases.last() != Some(&ph) {
            phases.push(ph);
        }
    }
    assert_eq!(
        EVENTS.load(Ordering::Relaxed),
        0,
        "the audio callback allocated or freed memory"
    );
    let (_, clock) = shared.clock.read().expect("the clock is published");
    assert!(clock.host_ns > 0, "clock snapshot written by the callback");
    assert!(phases.contains(&phase::TRANSITION), "phases {phases:?}");
    assert_eq!(phases.last(), Some(&phase::DONE), "phases {phases:?}");
    assert!(out.iter().any(|v| v.abs() > 0.01), "audible output");
}

/// Live input as a deck, the microphone with talkover and the absolute
/// timecode decoder: neither the audio callback nor the input callback may
/// allocate or free.
#[test]
fn live_input_microphone_and_absolute_timecode_never_allocate() {
    use core_audio::timecode::TimecodeType;
    use core_audio::timecode_abs::AbsDecoder;

    EVENTS.store(0, Ordering::Relaxed);
    let shared = Arc::new(Shared::new());
    let (mut tx, rx) = rtrb::RingBuffer::<Command>::new(256);
    let (gtx, mut grx) = rtrb::RingBuffer::new(64);
    let mut core = EngineCore::new(shared.clone(), SR, rx, gtx, None);
    // The sandbox, switched on and off while the live deck and the
    // microphone run.
    let (_, none) = rtrb::RingBuffer::new(1);
    let (sgtx, mut sgrx) = rtrb::RingBuffer::new(256);
    core.attach_sandbox(
        EngineCore::new(shared.clone(), SR, none, sgtx, None),
        Arc::new(Shared::with_epoch(shared.epoch)),
    );
    // Setup outside the callbacks (GUI side): a live deck A, a track on B.
    shared.live.rate.set(SR);
    shared.decks[0].live.set(true);
    tx.push(Command::Load {
        deck: 0,
        track: Arc::new(TrackBuffer::new(
            core_audio::LIVE_TRACK_ID,
            vec![0.0; 4],
            SR,
        )),
        grid: Arc::new(analysis::grid::BeatGrid::constant(120.0, 0.0)),
        cue_point: 0.0,
        hot_cues: [None; HOT_CUES],
        start_at: 0.0,
        play: true,
    })
    .unwrap();
    tx.push(Command::Load {
        deck: 1,
        track: track(1, 30.0, 330.0),
        grid: Arc::new(analysis::grid::BeatGrid::constant(124.0, 0.0)),
        cue_point: 0.0,
        hot_cues: [None; HOT_CUES],
        start_at: 0.0,
        play: true,
    })
    .unwrap();
    tx.push(Command::SetSync { deck: 0, on: true }).unwrap();
    tx.push(Command::SetSync { deck: 1, on: true }).unwrap();
    shared.mic.on.set(true);
    shared.mic.talk_on.set(true);
    shared.mic.to_phones.set(false);
    shared.mic.low_db.set(-6.0);
    shared.decks[1].vinyl.set(true);
    shared.decks[1].tc_mode.set(0);
    let mut abs = AbsDecoder::new(SR, TimecodeType::Carrier1000, false);
    let mut out = vec![0.0f32; 2 * 256];
    let mut n = 0usize;
    for b in 0..1500 {
        // Input callback: bus writes, timecode decode (armed too).
        ARMED.with(|a| a.set(true));
        for _ in 0..256 {
            let t = n as f32 / SR as f32;
            let s = (t * 220.0 * std::f32::consts::TAU).sin() * 0.4;
            let m =
                (t * 800.0 * std::f32::consts::TAU).sin() * if b % 400 < 200 { 0.4 } else { 0.0 };
            shared.live_bus[0].push(s, s);
            shared.live_bus[core_audio::NUM_DECKS].push(m, m);
            let ph = t * 1000.0 * std::f32::consts::TAU;
            abs.push(ph.cos() * 0.5, ph.sin() * 0.5);
            n += 1;
        }
        let _ = abs.reading();
        ARMED.with(|a| a.set(false));
        // The GUI side changes things while it runs.
        match b {
            300 => shared.live.direct.set(true),
            600 => shared.live.direct.set(false),
            700 => shared.decks[0].live_gain_db.set(6.0),
            800 => shared.mic.on.set(false),
            900 => shared.mic.on.set(true),
            1000 => shared.decks[1].tc_mode.set(1),
            1100 => shared.live.rate.set(0),
            1200 => shared.live.rate.set(SR),
            400 => tx.push(Command::Sandbox(true)).unwrap(),
            1010 => tx.push(Command::Sandbox(false)).unwrap(),
            1300 => tx.push(Command::Sandbox(true)).unwrap(),
            _ => {}
        }
        shared.decks[1].tc_pos.set(5.0 + b as f64 * 0.005);
        shared.decks[1].tc_remaining.set(100.0);
        ARMED.with(|a| a.set(true));
        core.process(&mut out, 2);
        ARMED.with(|a| a.set(false));
        while grx.pop().is_ok() {}
        while sgrx.pop().is_ok() {}
    }
    assert_eq!(
        EVENTS.load(Ordering::Relaxed),
        0,
        "a callback allocated or freed memory"
    );
    assert!(out.iter().any(|v| v.abs() > 0.01), "audible output");
}
