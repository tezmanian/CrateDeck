//! The master tap: one copy of the master output for everything that wants
//! it (recording, live broadcast, later AirPlay).
//!
//! The audio callback pushes every master frame into one pre-allocated
//! lock-free ring (about 2 s). A distributor thread drains it and hands the
//! blocks to every subscriber. Each subscriber has its own bounded queue: a
//! slow one (a stalled network) never holds up the others – when its queue is
//! full the oldest blocks are dropped and counted as dropouts.
//!
//! Blocks carry the sample rate and the position of their first frame since
//! the tap started, so events (a track change) can be placed exactly.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use rtrb::Consumer;

use crate::params::Shared;

/// Ring between the callback and the distributor: about 2 s at 48 kHz.
pub const TAP_RING: usize = 48_000 * 2 * 2;
/// Most frames in one block.
const BLOCK_FRAMES: usize = 4096;

/// A piece of the master signal.
#[derive(Debug, Clone)]
pub struct Block {
    /// Frames since the tap started (including frames dropped on the way).
    pub start: u64,
    /// Sample rate of the frames.
    pub rate: u32,
    /// Interleaved stereo samples.
    pub samples: Arc<[f32]>,
}

impl Block {
    /// Number of stereo frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
}

#[derive(Default)]
struct Queue {
    blocks: VecDeque<Block>,
    frames: usize,
    closed: bool,
}

struct Slot {
    q: Mutex<Queue>,
    cv: Condvar,
    max_frames: usize,
    dropped: AtomicU64,
}

impl Slot {
    fn push(&self, b: Block) {
        let Ok(mut q) = self.q.lock() else { return };
        q.frames += b.frames();
        q.blocks.push_back(b);
        // Full: the oldest data goes.
        while q.frames > self.max_frames && q.blocks.len() > 1 {
            if let Some(old) = q.blocks.pop_front() {
                q.frames -= old.frames();
                self.dropped
                    .fetch_add(old.frames() as u64, Ordering::Relaxed);
            }
        }
        drop(q);
        self.cv.notify_all();
    }

    fn close(&self) {
        if let Ok(mut q) = self.q.lock() {
            q.closed = true;
        }
        self.cv.notify_all();
    }
}

/// The receiving end of one subscriber.
pub struct Subscription {
    id: u64,
    slot: Arc<Slot>,
    tx: Sender<Msg>,
}

impl Subscription {
    /// The next block; `None` if nothing arrived within `wait` or the tap is
    /// closed (then [`Subscription::is_closed`] is true).
    pub fn recv(&self, wait: Duration) -> Option<Block> {
        let mut q = self.slot.q.lock().ok()?;
        if q.blocks.is_empty() && !q.closed {
            q = self.slot.cv.wait_timeout(q, wait).ok()?.0;
        }
        let b = q.blocks.pop_front()?;
        q.frames -= b.frames();
        Some(b)
    }

    /// Closed and fully drained.
    pub fn is_closed(&self) -> bool {
        self.slot
            .q
            .lock()
            .map(|q| q.closed && q.blocks.is_empty())
            .unwrap_or(true)
    }

    /// Frames dropped because this subscriber was too slow.
    pub fn dropped_frames(&self) -> u64 {
        self.slot.dropped.load(Ordering::Relaxed)
    }

    /// Frames waiting to be taken.
    pub fn queued_frames(&self) -> usize {
        self.slot.q.lock().map(|q| q.frames).unwrap_or(0)
    }

    /// Ask the distributor to stop: everything captured up to now still
    /// arrives, then the subscription is closed.
    pub fn end(&self) {
        let _ = self.tx.send(Msg::Remove(self.id));
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.end();
    }
}

enum Msg {
    Add(u64, Arc<Slot>, Sender<()>),
    Remove(u64),
    Source(Consumer<f32>),
    Quit,
}

/// Handle to subscribe to the master tap (clonable, any thread).
#[derive(Clone)]
pub struct TapHandle {
    tx: Sender<Msg>,
    next: Arc<AtomicU64>,
    frames: Arc<AtomicU64>,
}

impl TapHandle {
    /// A new subscriber with room for `max_frames` frames. Everything the
    /// engine renders from now on arrives.
    pub fn subscribe(&self, max_frames: usize) -> Subscription {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(Slot {
            q: Mutex::new(Queue::default()),
            cv: Condvar::new(),
            max_frames: max_frames.max(BLOCK_FRAMES),
            dropped: AtomicU64::new(0),
        });
        let (ack_tx, ack_rx) = crossbeam_channel::bounded(1);
        let _ = self.tx.send(Msg::Add(id, slot.clone(), ack_tx));
        // Registered before this returns (the distributor answers at once).
        let _ = ack_rx.recv_timeout(Duration::from_millis(500));
        Subscription {
            id,
            slot,
            tx: self.tx.clone(),
        }
    }

    /// Frames distributed since the tap started: the time signal for events.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
}

/// The distributor thread.
pub struct MasterTap {
    handle: TapHandle,
    thread: Option<JoinHandle<()>>,
}

impl MasterTap {
    /// Start distributing what `source` receives.
    pub fn spawn(shared: Arc<Shared>, source: Consumer<f32>) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let frames = Arc::new(AtomicU64::new(0));
        let f2 = frames.clone();
        let thread = std::thread::Builder::new()
            .name("cratedeck-tap".into())
            .spawn(move || run(rx, source, shared, f2))
            .ok();
        Self {
            handle: TapHandle {
                tx,
                next: Arc::new(AtomicU64::new(1)),
                frames,
            },
            thread,
        }
    }

    /// Handle for subscribing.
    pub fn handle(&self) -> TapHandle {
        self.handle.clone()
    }

    /// Use a new ring (the audio stream was rebuilt).
    pub fn set_source(&self, c: Consumer<f32>) {
        let _ = self.handle.tx.send(Msg::Source(c));
    }
}

impl Drop for MasterTap {
    fn drop(&mut self) {
        let _ = self.handle.tx.send(Msg::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Distributor {
    source: Consumer<f32>,
    shared: Arc<Shared>,
    frames: Arc<AtomicU64>,
    subs: Vec<(u64, Arc<Slot>)>,
    seen_dropped: u64,
}

impl Distributor {
    /// Hand out everything in the ring.
    fn drain(&mut self) {
        // Frames the engine could not push keep the time line right.
        let d = self.shared.master.tap_dropped.get();
        if d > self.seen_dropped {
            self.frames
                .fetch_add(d - self.seen_dropped, Ordering::Relaxed);
        }
        self.seen_dropped = d;
        loop {
            let n = (self.source.slots() / 2).min(BLOCK_FRAMES);
            if n == 0 {
                return;
            }
            let mut v = Vec::with_capacity(n * 2);
            for _ in 0..n * 2 {
                v.push(self.source.pop().unwrap_or(0.0));
            }
            let start = self.frames.fetch_add(n as u64, Ordering::Relaxed);
            if self.subs.is_empty() {
                continue;
            }
            let b = Block {
                start,
                rate: self.shared.master.sample_rate.get(),
                samples: v.into(),
            };
            for (_, s) in &self.subs {
                s.push(b.clone());
            }
        }
    }
}

fn run(rx: Receiver<Msg>, source: Consumer<f32>, shared: Arc<Shared>, frames: Arc<AtomicU64>) {
    let mut d = Distributor {
        source,
        shared,
        frames,
        subs: Vec::new(),
        seen_dropped: 0,
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Msg::Add(id, slot, ack)) => {
                // Hand out older audio first: the newcomer starts now.
                d.drain();
                d.subs.push((id, slot));
                let _ = ack.send(());
            }
            Ok(Msg::Remove(id)) => {
                d.drain();
                if let Some(i) = d.subs.iter().position(|(x, _)| *x == id) {
                    d.subs.remove(i).1.close();
                }
            }
            Ok(Msg::Source(c)) => {
                d.drain();
                d.source = c;
            }
            Ok(Msg::Quit) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                d.drain();
                for (_, s) in d.subs.drain(..) {
                    s.close();
                }
                return;
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => d.drain(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (rtrb::Producer<f32>, MasterTap) {
        let shared = Arc::new(Shared::new());
        shared.master.sample_rate.set(48_000);
        let (tx, rx) = rtrb::RingBuffer::new(TAP_RING);
        (tx, MasterTap::spawn(shared, rx))
    }

    fn push(tx: &mut rtrb::Producer<f32>, frames: usize, from: usize) {
        for i in from..from + frames {
            while tx.push(i as f32).is_err() {
                std::thread::sleep(Duration::from_millis(1));
            }
            while tx.push(-(i as f32)).is_err() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn collect(s: &Subscription) -> (Vec<f32>, Vec<u64>) {
        let (mut v, mut starts) = (Vec::new(), Vec::new());
        while let Some(b) = s.recv(Duration::from_millis(100)) {
            assert_eq!(b.rate, 48_000);
            starts.push(b.start);
            v.extend_from_slice(&b.samples);
        }
        (v, starts)
    }

    #[test]
    fn every_subscriber_gets_everything_in_order_with_a_time_line() {
        let (mut tx, tap) = setup();
        let h = tap.handle();
        let a = h.subscribe(1 << 20);
        let b = h.subscribe(1 << 20);
        push(&mut tx, 10_000, 0);
        a.end();
        let (va, starts) = collect(&a);
        assert!(a.is_closed());
        assert_eq!(va.len(), 20_000);
        assert_eq!(va[19_998], 9999.0);
        assert_eq!(starts[0], 0);
        assert!(starts.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(h.frames(), 10_000);
        let (vb, _) = collect(&b);
        assert_eq!(va, vb);
        // After unsubscribing, the others still get data.
        push(&mut tx, 100, 10_000);
        let (vb, s) = collect(&b);
        assert_eq!(vb.len(), 200);
        assert_eq!(s[0], 10_000);
    }

    #[test]
    fn a_slow_subscriber_loses_the_oldest_and_never_blocks_the_others() {
        let (mut tx, tap) = setup();
        let h = tap.handle();
        let slow = h.subscribe(BLOCK_FRAMES * 2);
        let fast = h.subscribe(1 << 20);
        let t = std::time::Instant::now();
        push(&mut tx, 200_000, 0);
        std::thread::sleep(Duration::from_millis(100));
        let (vf, _) = collect(&fast);
        assert_eq!(vf.len(), 400_000, "the fast one got everything");
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(slow.dropped_frames() > 150_000);
        assert!(slow.queued_frames() <= BLOCK_FRAMES * 2);
        let (vs, _) = collect(&slow);
        // The newest data is what survives.
        assert_eq!(*vs.last().unwrap(), -199_999.0);
        assert_eq!(fast.dropped_frames(), 0);
    }
}
