//! The bridge between the Mixxx script interface and CrateDeck.
//!
//! A [`Backend`] is the CrateDeck side in CrateDeck's own terms (targets of
//! the MIDI mappings, `docs/mappings.md`). [`BridgeHost`] translates what
//! scripts do (`engine.setValue('[Channel1]', 'play', 1)`, scratching, …)
//! with the translation table of the XML import, so nothing is implemented
//! twice: the app's backend calls the same code as the native MIDI targets.
//!
//! [`Runner`] drives a whole mapping: it loads the scripts, calls `init()`,
//! hands MIDI messages to the `script-binding` functions, runs timers and
//! connections, and sends the LEDs of the XML `outputs` when they change
//! (at most about 30 times a second each). After three errors in a row the
//! script is stopped; the rest of CrateDeck goes on.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use midi::mixxx::{self, table, Output, Preset};

use crate::{library, Host, Limits, Script, ScriptError};

/// The CrateDeck side. Targets are the names of the MIDI mappings
/// (`deck1.play`, `deck2.eq_low`, `mixer.crossfader`, `library.browse` …).
pub trait Backend {
    /// A button: pressed or released.
    fn button(&mut self, target: &str, pressed: bool);
    /// A fader or knob, 0..1 as a controller sends it.
    fn absolute(&mut self, target: &str, value: f64);
    /// An encoder: steps (positive = clockwise).
    fn relative(&mut self, target: &str, steps: i32);
    /// A value for a script, in Mixxx's range and names (`None` = unknown).
    fn get(&mut self, group: &str, key: &str) -> Option<f64>;
    /// `engine.scratchEnable`.
    fn scratch_enable(&mut self, deck: u32, intervals: f64, rpm: f64, alpha: f64, beta: f64);
    /// `engine.scratchTick`.
    fn scratch_tick(&mut self, deck: u32, ticks: f64);
    /// `engine.scratchDisable`.
    fn scratch_disable(&mut self, deck: u32);
    /// `engine.isScratching`.
    fn is_scratching(&mut self, deck: u32) -> bool;
    /// BRAKE on/off.
    fn brake(&mut self, deck: u32, on: bool);
    /// SPINBACK on/off.
    fn spinback(&mut self, deck: u32, on: bool);
    /// Soft start on/off.
    fn soft_start(&mut self, deck: u32, on: bool);
    /// Soft takeover of a control.
    fn soft_takeover(&mut self, group: &str, key: &str, on: bool);
    /// Ignore the next hardware value of a control (after a software change).
    fn soft_takeover_ignore_next(&mut self, group: &str, key: &str);
    /// Raw MIDI bytes to the controller (LEDs, SysEx).
    fn send_midi(&mut self, bytes: &[u8]);
    /// A HID report to the controller (`kind`, report id, data without id).
    fn send_hid(&mut self, _kind: crate::HidReport, _id: u8, _data: &[u8]) {}
    /// A HID report read on request (empty = none).
    fn get_hid(&mut self, _kind: crate::HidReport, _id: u8) -> Vec<u8> {
        Vec::new()
    }
    /// A line for the log.
    fn log(&mut self, text: &str);
}

/// Controls that keep a state: setting them compares with the state and
/// presses only when it differs. All others press and release.
const STATEFUL: &[&str] = &["play", "sync", "keylock", "pfl", "slip", "reverse"];

/// Mixxx's value → the 0..1 a controller would send.
pub fn to_unit(key: &str, v: f64) -> f64 {
    let u = match key {
        "rate" | "crossfader" | "headMix" => (v + 1.0) / 2.0,
        // 0..4 with neutral at 1: the knob's centre.
        "pregain" | "parameter1" | "parameter2" | "parameter3" => v / 2.0,
        _ => v,
    };
    u.clamp(0.0, 1.0)
}

/// What scripts did that CrateDeck has no counterpart for.
#[derive(Debug, Default, Clone)]
pub struct Unmapped {
    /// `[Group] key` of writes without a counterpart.
    pub writes: BTreeSet<String>,
    /// `[Group] key` of reads without a value.
    pub reads: BTreeSet<String>,
}

/// Reads a file of the mapping by name.
type FileReader = Box<dyn Fn(&str) -> Option<String>>;

/// The Mixxx host for a [`Backend`].
pub struct BridgeHost<B: Backend> {
    /// The CrateDeck side.
    pub backend: B,
    /// What was asked for and does not exist.
    pub unmapped: Unmapped,
    /// Values scripts wrote to controls CrateDeck does not have (read back).
    shadow: BTreeMap<(String, String), f64>,
    read_file: FileReader,
    scratch: [ScratchState; 4],
}

/// Velocity scratching as the HID scripts do it (`scratch2_enable`,
/// `scratch2`, `jog`): the velocity is turned into whole ticks of the jog
/// path, once per millisecond, so a flood of small reports gives an even
/// movement (ticks are bundled per tick of the script thread).
#[derive(Default, Clone, Copy)]
struct ScratchState {
    on: bool,
    /// Audio seconds per second (1.0 = normal speed).
    vel: f64,
    /// Ticks not yet sent.
    frac: f64,
    at: Option<Instant>,
}

/// Audio seconds one tick stands for (600 ticks per turn at 33⅓ rpm).
const SECS_PER_TICK: f64 = 60.0 / (100.0 / 3.0) / 600.0;

fn deck_group(g: &str) -> Option<usize> {
    let n: usize = g
        .strip_prefix("[Channel")?
        .strip_suffix(']')?
        .parse()
        .ok()?;
    (1..=4).contains(&n).then_some(n - 1)
}

impl<B: Backend> BridgeHost<B> {
    /// Turn the wheel velocities into ticks (call about every millisecond).
    pub fn tick_scratch(&mut self, now: Instant) {
        for d in 0..4 {
            let s = &mut self.scratch[d];
            let dt =
                s.at.map(|t| now.duration_since(t).as_secs_f64())
                    .unwrap_or(0.0);
            s.at = Some(now);
            if s.on {
                s.frac += s.vel * dt / SECS_PER_TICK;
            }
            let n = s.frac.trunc();
            if n != 0.0 {
                s.frac -= n;
                self.backend.scratch_tick(d as u32 + 1, n);
            }
        }
    }

    /// A host over `backend`; `read_file` serves `engine.include`.
    pub fn new(backend: B, read_file: impl Fn(&str) -> Option<String> + 'static) -> Self {
        Self {
            backend,
            unmapped: Unmapped::default(),
            shadow: BTreeMap::new(),
            scratch: [ScratchState::default(); 4],
            read_file: Box::new(read_file),
        }
    }
}

impl<B: Backend> Host for BridgeHost<B> {
    fn get_value(&mut self, g: &str, k: &str) -> f64 {
        if let Some(v) = self.backend.get(g, k) {
            return v;
        }
        if let Some(v) = self.shadow.get(&(g.to_string(), k.to_string())) {
            return *v;
        }
        self.unmapped.reads.insert(format!("{g} {k}"));
        0.0
    }

    fn set_value(&mut self, g: &str, k: &str, v: f64) {
        if let Some(d) = deck_group(g) {
            let handled = match k {
                "scratch2_enable" => {
                    let on = v > 0.5;
                    if on && !self.scratch[d].on {
                        self.scratch[d] = ScratchState {
                            on: true,
                            ..Default::default()
                        };
                        self.backend
                            .scratch_enable(d as u32 + 1, 600.0, 100.0 / 3.0, 0.0, 0.0);
                    } else if !on && self.scratch[d].on {
                        self.scratch[d] = ScratchState::default();
                        self.backend.scratch_disable(d as u32 + 1);
                    }
                    true
                }
                "scratch2" => {
                    self.scratch[d].vel = v;
                    true
                }
                _ => false,
            };
            if handled {
                self.shadow.insert((g.to_string(), k.to_string()), v);
                return;
            }
        }
        let Some(t) = table::control(g, k) else {
            self.unmapped.writes.insert(format!("{g} {k}"));
            self.shadow.insert((g.to_string(), k.to_string()), v);
            return;
        };
        let on = v > 0.5;
        match t.kind {
            table::Kind::Button => {
                let name = t.target.rsplit('.').next().unwrap_or("");
                if STATEFUL.contains(&name) {
                    let now = self.backend.get(g, k).unwrap_or(0.0) > 0.5;
                    if now != on {
                        self.backend.button(&t.target, true);
                        self.backend.button(&t.target, false);
                    }
                } else {
                    self.backend.button(&t.target, on);
                }
            }
            table::Kind::Absolute => self.backend.absolute(&t.target, to_unit(k, v)),
            table::Kind::Relative => {
                let steps = if v.abs() < 1.0 { v.signum() } else { v.round() };
                if steps != 0.0 {
                    self.backend.relative(&t.target, steps as i32);
                }
            }
        }
    }

    fn default_value(&mut self, _g: &str, k: &str) -> f64 {
        match k {
            "volume" | "pregain" | "parameter1" | "parameter2" | "parameter3" => 1.0,
            "super1" => 0.5,
            _ => 0.0,
        }
    }

    fn send_short(&mut self, s: u8, a: u8, b: u8) {
        self.backend.send_midi(&[s, a, b]);
    }
    fn send_sysex(&mut self, bytes: &[u8]) {
        self.backend.send_midi(bytes);
    }
    fn log(&mut self, text: &str) {
        self.backend.log(text);
    }
    fn send_hid(&mut self, kind: crate::HidReport, id: u8, data: &[u8]) {
        self.backend.send_hid(kind, id, data);
    }
    fn get_hid(&mut self, kind: crate::HidReport, id: u8) -> Vec<u8> {
        self.backend.get_hid(kind, id)
    }
    fn soft_takeover(&mut self, g: &str, k: &str, on: bool) {
        self.backend.soft_takeover(g, k, on);
    }
    fn soft_takeover_ignore_next(&mut self, g: &str, k: &str) {
        self.backend.soft_takeover_ignore_next(g, k);
    }
    fn scratch_enable(&mut self, d: u32, i: f64, r: f64, a: f64, b: f64) {
        self.backend.scratch_enable(d, i, r, a, b);
    }
    fn scratch_tick(&mut self, d: u32, t: f64) {
        self.backend.scratch_tick(d, t);
    }
    fn scratch_disable(&mut self, d: u32) {
        self.backend.scratch_disable(d);
    }
    fn is_scratching(&mut self, d: u32) -> bool {
        self.backend.is_scratching(d)
    }
    fn brake(&mut self, d: u32, on: bool) {
        self.backend.brake(d, on);
    }
    fn spinback(&mut self, d: u32, on: bool) {
        self.backend.spinback(d, on);
    }
    fn soft_start(&mut self, d: u32, on: bool) {
        self.backend.soft_start(d, on);
    }
    fn include_source(&mut self, name: &str) -> Option<String> {
        (self.read_file)(name)
    }
}

/// After this many errors in a row a script is stopped.
pub const MAX_ERRORS: u32 = 3;

/// Shortest time between two messages to one LED (about 30 Hz).
pub const LED_INTERVAL: Duration = Duration::from_millis(33);

struct Handler {
    channel: u8,
    kind: u8,
    midino: u8,
    path: String,
    group: String,
}

struct Led {
    out: Output,
    last: Option<u8>,
    at: Instant,
}

/// A mapping's scripts, running.
pub struct Runner<B: Backend + 'static> {
    script: Script,
    host: Rc<RefCell<BridgeHost<B>>>,
    handlers: Vec<Handler>,
    leds: Vec<Led>,
    prefix: String,
    errors: u32,
    stopped: Option<String>,
    last_poll: Instant,
}

fn kind_of(status: u8) -> u8 {
    match status & 0xF0 {
        0x80 | 0x90 => 0x90,
        s => s,
    }
}

impl<B: Backend + 'static> Runner<B> {
    /// Load the scripts of a mapping and call `init()`. `read` serves the
    /// script files of the mapping by (relative) name.
    pub fn start(
        xml: &str,
        read: impl Fn(&str) -> Option<String> + 'static,
        backend: B,
    ) -> Result<Self, String> {
        let preset: Preset = mixxx::parse_xml(xml).map_err(|e| e.to_string())?;
        let read = Rc::new(read);
        let r2 = read.clone();
        let host = Rc::new(RefCell::new(BridgeHost::new(backend, move |n| r2(n))));
        let script = Script::new(host.clone(), Limits::default()).map_err(|e| e.to_string())?;
        let sources: Vec<String> = preset
            .scripts
            .iter()
            .filter_map(|f| {
                library(&f.filename)
                    .map(str::to_string)
                    .or_else(|| read(&f.filename))
            })
            .collect();
        if !preset
            .scripts
            .iter()
            .any(|f| f.filename.ends_with("common-controller-scripts.js"))
        {
            let clash = crate::clashing_names(&sources);
            let src = if clash.is_empty() {
                crate::COMMON_SCRIPTS.to_string()
            } else {
                crate::common_without(&clash)
            };
            script
                .eval(&src)
                .map_err(|e| format!("common-controller-scripts.js: {e}"))?;
        }
        script.set_settings(preset.settings.clone());
        for f in preset
            .scripts
            .iter()
            .filter(|f| !f.filename.ends_with(".qml"))
        {
            let src = library(&f.filename)
                .map(str::to_string)
                .or_else(|| read(&f.filename))
                .ok_or_else(|| format!("Skriptdatei {} fehlt", f.filename))?;
            script
                .eval(&src)
                .map_err(|e| format!("{}: {e}", f.filename))?;
        }
        let prefix = preset
            .scripts
            .iter()
            .map(|f| f.prefix.as_str())
            .find(|p| !p.is_empty())
            .unwrap_or("")
            .to_string();
        let with_prefix = |n: &str| {
            if prefix.is_empty() {
                n.to_string()
            } else {
                format!("{prefix}.{n}")
            }
        };
        let handlers = preset
            .controls
            .iter()
            .filter(|c| c.options.iter().any(|o| o == "script-binding"))
            .map(|c| Handler {
                channel: c.status & 0x0F,
                kind: kind_of(c.status),
                midino: c.midino,
                path: if script.has_function(&c.key) {
                    c.key.clone()
                } else {
                    with_prefix(&c.key)
                },
                group: c.group.clone(),
            })
            .collect();
        let now = Instant::now();
        let leds = preset
            .outputs
            .iter()
            .map(|o| Led {
                out: o.clone(),
                last: None,
                at: now,
            })
            .collect();
        let r = Self {
            script,
            host,
            handlers,
            leds,
            prefix: prefix.clone(),
            errors: 0,
            stopped: None,
            last_poll: now,
        };
        let init = with_prefix("init");
        if r.script.has_function(&init) {
            r.script
                .call_init(&init, &preset.controller_id)
                .map_err(|e| format!("init: {e}"))?;
        }
        Ok(r)
    }

    fn note(&mut self, r: Result<(), ScriptError>) {
        match r {
            Ok(()) => self.errors = 0,
            Err(e) => {
                self.errors += 1;
                tracing::warn!("Mixxx-Skript: {e}");
                if self.errors >= MAX_ERRORS && self.stopped.is_none() {
                    self.stopped = Some(e.to_string());
                }
            }
        }
    }

    /// Why the script was stopped (three errors in a row), if it was.
    pub fn stopped(&self) -> Option<&str> {
        self.stopped.as_deref()
    }

    /// A raw MIDI message from the controller: handed to the script function
    /// bound to it. Returns whether a script function is bound to it.
    pub fn message(&mut self, bytes: &[u8]) -> bool {
        let (Some(&s), d1, d2) = (
            bytes.first(),
            bytes.get(1).copied().unwrap_or(0),
            bytes.get(2).copied().unwrap_or(0),
        ) else {
            return false;
        };
        if !(0x80..0xF0).contains(&s) {
            return false;
        }
        let hits: Vec<(String, String)> = self
            .handlers
            .iter()
            .filter(|h| {
                h.channel == s & 0x0F && h.kind == kind_of(s) && (h.kind == 0xE0 || h.midino == d1)
            })
            .map(|h| (h.path.clone(), h.group.clone()))
            .collect();
        if hits.is_empty() {
            return false;
        }
        if self.stopped.is_some() {
            return true;
        }
        for (path, group) in hits {
            let r = self.script.call_handler(&path, s & 0x0F, d1, d2, s, &group);
            self.note(r);
        }
        true
    }

    /// A HID input report from the controller: handed to
    /// `Prefix.incomingData(data, length)`. Returns whether the script has
    /// such a function.
    pub fn hid(&mut self, data: &[u8]) -> bool {
        let path = if self.prefix.is_empty() {
            "incomingData".to_string()
        } else {
            format!("{}.incomingData", self.prefix)
        };
        let path = if self.script.has_function(&path) {
            path
        } else {
            "incomingData".to_string()
        };
        if !self.script.has_function(&path) {
            return false;
        }
        if self.stopped.is_some() {
            return true;
        }
        let r = self.script.call_incoming(&path, data);
        self.note(r);
        true
    }

    /// Timers, connections and LEDs; call about every millisecond.
    pub fn tick(&mut self, now: Instant) {
        if self.stopped.is_some() {
            return;
        }
        self.host.borrow_mut().tick_scratch(now);
        let r = self.script.tick(now);
        self.note(r);
        if now.duration_since(self.last_poll) >= Duration::from_millis(10) {
            self.last_poll = now;
            let r = self.script.poll(now);
            self.note(r);
        }
        // LEDs of the XML outputs: only when the value changes.
        for i in 0..self.leds.len() {
            let (out, last, at) = {
                let l = &self.leds[i];
                (l.out.clone(), l.last, l.at)
            };
            if last.is_some() && now.duration_since(at) < LED_INTERVAL {
                continue;
            }
            let v = {
                let mut h = self.host.borrow_mut();
                h.backend.get(&out.group, &out.key)
            };
            let Some(v) = v else { continue };
            let on = v >= f64::from(out.minimum) && v <= f64::from(out.maximum.max(out.minimum));
            let byte = if on { out.on } else { out.off };
            if last != Some(byte) {
                self.host
                    .borrow_mut()
                    .backend
                    .send_midi(&[out.status, out.midino, byte]);
                self.leds[i].last = Some(byte);
                self.leds[i].at = now;
            }
        }
    }

    /// `shutdown()`: when the controller is let go or the program ends.
    pub fn shutdown(&mut self) {
        let sd = if self.prefix.is_empty() {
            "shutdown".to_string()
        } else {
            format!("{}.shutdown", self.prefix)
        };
        if self.script.has_function(&sd) {
            let r = self.script.call(&sd, &[]);
            if let Err(e) = r {
                tracing::warn!("Mixxx-Skript shutdown: {e}");
            }
        }
    }

    /// `engine.*` functions the scripts used that are not rebuilt.
    pub fn unsupported(&self) -> Vec<String> {
        self.script.unsupported()
    }

    /// What the scripts asked for that CrateDeck does not have.
    pub fn unmapped(&self) -> Unmapped {
        self.host.borrow().unmapped.clone()
    }

    /// Run `f` on the backend (tests, the app).
    pub fn with_backend<T>(&self, f: impl FnOnce(&mut B) -> T) -> T {
        f(&mut self.host.borrow_mut().backend)
    }
}

/// Messages to a script thread.
pub enum Msg {
    /// A raw MIDI message from the controller.
    Midi(Vec<u8>),
    /// A HID input report (with the report id as first byte).
    Hid(Vec<u8>),
    /// Stop: `shutdown()` is called, the thread ends.
    Stop,
}

/// State of a script thread, for the status line and the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// `init()` ran and the thread is going.
    pub running: bool,
    /// The script was stopped (message) or could not start.
    pub error: Option<String>,
}

/// A running script thread.
pub struct Handle {
    /// Messages to the thread.
    pub tx: crossbeam_channel::Sender<Msg>,
    /// Its state.
    pub status: std::sync::Arc<std::sync::Mutex<Status>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Handle {
    /// Pass a raw message on (never blocks).
    pub fn send(&self, bytes: &[u8]) {
        let _ = self.tx.try_send(Msg::Midi(bytes.to_vec()));
    }

    /// The thread's state.
    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Pass a HID input report on (never blocks).
    pub fn send_hid(&self, bytes: &[u8]) {
        let _ = self.tx.try_send(Msg::Hid(bytes.to_vec()));
    }

    /// Stop the thread (calls `shutdown()`) and wait for it.
    pub fn stop(mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Start a script thread for a mapping. The backend is made inside the
/// thread (it need not be `Send` itself, only its factory).
pub fn spawn<B: Backend + 'static>(
    xml: String,
    dir: std::path::PathBuf,
    make_backend: impl FnOnce() -> B + Send + 'static,
) -> Handle {
    let (tx, rx) = crossbeam_channel::bounded::<Msg>(4096);
    let status = std::sync::Arc::new(std::sync::Mutex::new(Status::default()));
    let st = status.clone();
    let join = std::thread::Builder::new()
        .name("cratedeck-mixxx-script".into())
        .spawn(move || {
            let d2 = dir.clone();
            let mut runner = match Runner::start(
                &xml,
                move |n| std::fs::read_to_string(d2.join(n)).ok(),
                make_backend(),
            ) {
                Ok(r) => r,
                Err(e) => {
                    if let Ok(mut s) = st.lock() {
                        s.error = Some(e);
                    }
                    return;
                }
            };
            if let Ok(mut s) = st.lock() {
                s.running = true;
            }
            loop {
                match rx.recv_timeout(Duration::from_millis(1)) {
                    Ok(Msg::Midi(b)) => {
                        runner.message(&b);
                    }
                    Ok(Msg::Hid(b)) => {
                        runner.hid(&b);
                    }
                    Ok(Msg::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                        runner.shutdown();
                        break;
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                }
                runner.tick(Instant::now());
                if let Some(e) = runner.stopped() {
                    if let Ok(mut s) = st.lock() {
                        s.running = false;
                        s.error = Some(e.to_string());
                    }
                }
            }
            if let Ok(mut s) = st.lock() {
                s.running = false;
            }
        })
        .ok();
    Handle { tx, status, join }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// What CrateDeck would be asked to do, normalised so that the native
    /// mapping and the Mixxx mapping can be compared.
    type Both = (Vec<Vec<Ev>>, Vec<Vec<Ev>>, Runner<SharedRec>, SharedRec);

    #[derive(Debug, Clone, PartialEq)]
    enum Ev {
        Button(String, bool),
        Abs(String, i32),
        Rel(String, i32),
        ScratchOn(u32),
        ScratchOff(u32),
        ScratchTick(u32, i32),
        Bend(String, i32),
        Midi(Vec<u8>),
    }

    #[derive(Default)]
    struct Rec {
        ev: Vec<Ev>,
        values: HashMap<(String, String), f64>,
        scratching: [bool; 5],
    }

    #[derive(Clone, Default)]
    struct SharedRec(Rc<RefCell<Rec>>);

    impl Backend for SharedRec {
        fn button(&mut self, t: &str, p: bool) {
            self.0.borrow_mut().ev.push(Ev::Button(t.into(), p));
        }
        fn absolute(&mut self, t: &str, v: f64) {
            self.0
                .borrow_mut()
                .ev
                .push(Ev::Abs(t.into(), (v * 100.0).round() as i32));
        }
        fn relative(&mut self, t: &str, s: i32) {
            let ev = if t.ends_with(".jog_bend") {
                Ev::Bend(t.into(), s.signum())
            } else {
                Ev::Rel(t.into(), s)
            };
            self.0.borrow_mut().ev.push(ev);
        }
        fn get(&mut self, g: &str, k: &str) -> Option<f64> {
            Some(
                *self
                    .0
                    .borrow()
                    .values
                    .get(&(g.into(), k.into()))
                    .unwrap_or(&0.0),
            )
        }
        fn scratch_enable(&mut self, d: u32, _i: f64, _r: f64, _a: f64, _b: f64) {
            let mut s = self.0.borrow_mut();
            s.scratching[d as usize % 5] = true;
            s.ev.push(Ev::ScratchOn(d));
        }
        fn scratch_tick(&mut self, d: u32, t: f64) {
            self.0
                .borrow_mut()
                .ev
                .push(Ev::ScratchTick(d, (t as i32).signum()));
        }
        fn scratch_disable(&mut self, d: u32) {
            let mut s = self.0.borrow_mut();
            s.scratching[d as usize % 5] = false;
            s.ev.push(Ev::ScratchOff(d));
        }
        fn is_scratching(&mut self, d: u32) -> bool {
            self.0.borrow().scratching[d as usize % 5]
        }
        fn brake(&mut self, _d: u32, _o: bool) {}
        fn spinback(&mut self, _d: u32, _o: bool) {}
        fn soft_start(&mut self, _d: u32, _o: bool) {}
        fn soft_takeover(&mut self, _g: &str, _k: &str, _o: bool) {}
        fn soft_takeover_ignore_next(&mut self, _g: &str, _k: &str) {}
        fn send_midi(&mut self, b: &[u8]) {
            self.0.borrow_mut().ev.push(Ev::Midi(b.to_vec()));
        }
        fn log(&mut self, _t: &str) {}
    }

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/mixxx/");
    const MAPPINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../mappings/");

    fn recording(path: &str) -> Vec<Vec<u8>> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                l.split('#')
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .skip(1)
                    .map(|p| u8::from_str_radix(p, 16).unwrap())
                    .collect()
            })
            .collect()
    }

    /// Events of a mapping's native entries for a message (the router of 4a).
    fn native_events(
        r: &mut midi::compiled::Router<String>,
        bytes: &[u8],
        scratching: &mut [bool; 5],
    ) -> Vec<Ev> {
        let Some(ev) = midi::parse(bytes) else {
            return vec![];
        };
        let mut hits = Vec::new();
        r.handle(&ev, |e, h| {
            hits.push((
                e.binding.target.clone(),
                e.binding.mode,
                h,
                e.binding.pad_mode.clone(),
            ))
        });
        let mut out = Vec::new();
        for (target, mode, h, pad_mode) in hits {
            let t = target
                .replace("side1.", "deck1.")
                .replace("side2.", "deck2.");
            // A pad is named by what it does in the mode the device is in:
            // "hot cue 1 of deck A", "loop of 4 beats", "sampler slot 5".
            if let (Some(pm), Some(k)) = (
                pad_mode.as_deref(),
                t.rsplit('.')
                    .next()
                    .and_then(|x| x.strip_prefix("pad_"))
                    .and_then(|k| k.parse::<usize>().ok()),
            ) {
                let deck = t.split('.').next().unwrap_or("deck1");
                let name = match pm {
                    "hotcue" if h.layer == midi::Layer::Shift => {
                        Some(format!("{deck}.hotcue{k}_clear"))
                    }
                    "hotcue" => Some(format!("{deck}.hotcue{k}")),
                    "loop" if k <= 4 => Some(format!("{deck}.beatloop_{}", [1, 2, 4, 8][k - 1])),
                    "sampler" => Some(format!("sampler.slot{k}")),
                    _ => None,
                };
                if let Some(n) = name {
                    out.push(Ev::Button(n, h.pressed));
                    continue;
                }
            }
            let deck = t
                .strip_prefix("deck")
                .and_then(|r| r.chars().next())
                .and_then(|c| c.to_digit(10))
                .unwrap_or(0);
            match mode {
                midi::ControlMode::Button if t.ends_with(".jog_touch") => {
                    scratching[deck as usize % 5] = h.pressed;
                    out.push(if h.pressed {
                        Ev::ScratchOn(deck)
                    } else {
                        Ev::ScratchOff(deck)
                    });
                }
                midi::ControlMode::Button => out.push(Ev::Button(t, h.pressed)),
                midi::ControlMode::Absolute => {
                    out.push(Ev::Abs(t, (h.value as f64 * 100.0).round() as i32))
                }
                midi::ControlMode::Relative if t.ends_with(".jog") => {
                    out.push(if scratching[deck as usize % 5] {
                        Ev::ScratchTick(deck, h.steps.signum())
                    } else {
                        Ev::Bend(t.replace(".jog", ".jog_bend"), h.steps.signum())
                    })
                }
                midi::ControlMode::Relative => out.push(if t.ends_with(".jog_bend") {
                    Ev::Bend(t, h.steps.signum())
                } else {
                    Ev::Rel(t, h.steps)
                }),
            }
        }
        out
    }

    /// Run a recording through the native mapping and through the Mixxx
    /// mapping (its XML entries plus its scripts) and return both event lists.
    fn both(native_toml: &str, xml: &str, rec: &str) -> Both {
        let messages = recording(rec);
        let native = midi::Mapping::parse(
            &std::fs::read_to_string(format!("{MAPPINGS}{native_toml}")).unwrap(),
        )
        .unwrap();
        let mut nr = midi::compiled::Router::new(native, |t| Some(t.to_string()));
        let mut ns = [false; 5];
        let a: Vec<Vec<Ev>> = messages
            .iter()
            .map(|m| native_events(&mut nr, m, &mut ns))
            .collect();

        let text = std::fs::read_to_string(format!("{DIR}{xml}")).unwrap();
        let imported = midi::mixxx::import(&midi::mixxx::parse_xml(&text).unwrap());
        let mut mr = midi::compiled::Router::new(imported.mapping, |t| Some(t.to_string()));
        let rec_backend = SharedRec::default();
        let probe = rec_backend.clone();
        let mut runner = Runner::start(
            &text,
            |n| std::fs::read_to_string(format!("{DIR}{n}")).ok(),
            rec_backend,
        )
        .unwrap();
        // What init() sent and the first look at all LEDs is not part of the comparison.
        runner.tick(Instant::now());
        probe.0.borrow_mut().ev.clear();
        let mut ms = [false; 5];
        let mut b = Vec::new();
        for m in &messages {
            let mut evs = native_events(&mut mr, m, &mut ms);
            runner.message(m);
            runner.tick(Instant::now());
            // Script events of this message (scratch state of the script side).
            evs.append(&mut probe.0.borrow_mut().ev);
            b.push(evs);
        }
        (a, b, runner, probe)
    }

    #[test]
    fn the_starlight_mixxx_mapping_acts_like_the_native_one() {
        let (a, b, mut runner, probe) = both(
            "hercules-djcontrol-starlight.toml",
            "Hercules DJControl Starlight.midi.xml",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/midi/starlight-reference.rec"
            ),
        );
        assert_eq!(a.len(), b.len());
        // Differences, each with its reason (message numbers of the recording).
        let allowed: HashMap<usize, &str> = [
            // The script of the Mixxx mapping lights the cue/master LEDs under Shift.
            (19, "shift lights the PFL LEDs (script)"),
            (31, "shift lights the PFL LEDs (script)"),
            (40, "shift lights the PFL LEDs (script)"),
            (45, "shift lights the PFL LEDs (script)"),
            // Shift + jog: CrateDeck winds fast (jog_seek), Mixxx scratches faster.
            (
                27,
                "shift+jog: native jog_seek, Mixxx scratchTick with factor",
            ),
            // Mixxx has one control (super1) for Shift+Filter and Shift+Bass.
            (30, "shift+bass: native fx2.param, Mixxx super1 = fx2.wet"),
            // The FX pads of the device: the native mapping uses CrateDeck's own
            // performance pads (slip, reverse, censor, brake), the Mixxx mapping
            // switches effects 1-3 of the unit and selects effects.
            (36, "FX pad: native performance pad, Mixxx effect switch"),
            (37, "FX pad: native performance pad, Mixxx effect switch"),
            (
                43,
                "Shift FX pad: native performance pad, Mixxx effect selector",
            ),
            (
                44,
                "Shift FX pad: native performance pad, Mixxx effect selector",
            ),
        ]
        .into_iter()
        .collect();
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            if x != y {
                assert!(
                    allowed.contains_key(&i),
                    "message {i} differs unexplained:\n native {x:?}\n mixxx  {y:?}"
                );
            }
        }
        // The same number of messages are identical as there are unexplained ones: all.
        assert_eq!(
            a.iter().zip(&b).filter(|(x, y)| x != y).count(),
            allowed.len()
        );
        // LEDs: the lamp states of deck 1 give the same bytes as the native mapping.
        let native = midi::Mapping::parse(
            &std::fs::read_to_string(format!("{MAPPINGS}hercules-djcontrol-starlight.toml"))
                .unwrap(),
        )
        .unwrap();
        for (n, (key, state)) in [
            ("play_indicator", "side1.play"),
            ("cue_indicator", "side1.cue"),
            ("sync_enabled", "side1.sync"),
            ("pfl", "side1.pfl"),
        ]
        .into_iter()
        .enumerate()
        {
            let o = native.outputs.iter().find(|o| o.state == state).unwrap();
            probe
                .0
                .borrow_mut()
                .values
                .insert(("[Channel1]".into(), key.into()), 1.0);
            probe.0.borrow_mut().ev.clear();
            runner.tick(Instant::now() + Duration::from_millis(200 * (n as u64 + 1)));
            let sent = probe.0.borrow().ev.clone();
            assert!(
                sent.contains(&Ev::Midi(o.message(true).to_vec())),
                "{state}: native {:?} not in {sent:?}",
                o.message(true)
            );
            probe
                .0
                .borrow_mut()
                .values
                .insert(("[Channel1]".into(), key.into()), 0.0);
        }
    }

    #[test]
    fn the_flx4_mixxx_mapping_acts_like_the_native_one_and_keeps_the_device_alive() {
        let rec = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/midi/ddj-flx4-reference.rec"
        );
        let (a, b, mut runner, probe) =
            both("pioneer-ddj-flx4.toml", "Pioneer-DDJ-FLX4.midi.xml", rec);
        assert_eq!(a.len(), b.len());
        assert_eq!(a.len(), 56);
        // (56 messages: the Shift button is held around the Shift variants.)
        // What is left is solved on purpose differently in Mixxx's script.
        let allowed: HashMap<usize, &str> = [
            (4, "BEAT SYNC: the script sets the state, one press and release when the message arrives"),
            (5, "BEAT SYNC: nothing more to do on the release message"),
            (40, "sampler pad: the script plays only a loaded sampler, there is none in the test"),
            (41, "sampler pad: the script plays only a loaded sampler, there is none in the test"),
            (53, "Shift + jog: native fast winding, the script bends while the wheel is not touched"),
            (54, "Shift + jog: native fast winding, the script bends while the wheel is not touched"),
        ]
        .into_iter()
        .collect();
        let msgs = recording(rec);
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            if x != y {
                assert!(
                    allowed.contains_key(&i),
                    "message {i} {:02X?} differs unexplained:\n native {x:?}\n mixxx  {y:?}",
                    msgs[i]
                );
            }
        }
        assert_eq!(
            a.iter().zip(&b).filter(|(x, y)| x != y).count(),
            allowed.len()
        );
        // The keep-alive SysEx goes out regularly from the script's timer.
        probe.0.borrow_mut().ev.clear();
        let t0 = Instant::now();
        for s in 1..=10 {
            runner.tick(t0 + Duration::from_secs(s));
        }
        let sysex: Vec<Vec<u8>> = probe
            .0
            .borrow()
            .ev
            .iter()
            .filter_map(|e| match e {
                Ev::Midi(b) if b.first() == Some(&0xF0) => Some(b.clone()),
                _ => None,
            })
            .collect();
        assert!(sysex.len() >= 2, "keep-alive sent {} times", sysex.len());
        assert!(sysex
            .iter()
            .all(|m| m == &sysex[0] && m.last() == Some(&0xF7)));
    }

    #[test]
    fn the_exported_starlight_mapping_loads_and_acts_like_the_native_one() {
        let native_text =
            std::fs::read_to_string(format!("{MAPPINGS}hercules-djcontrol-starlight.toml"))
                .unwrap();
        let native = midi::Mapping::parse(&native_text).unwrap();
        let ex = midi::mixxx::export::export(&native);
        assert!(ex.script.contains("GPL-2.0-or-later") && ex.xml.contains("GPL-2.0-or-later"));
        assert!(
            !ex.losses.is_empty(),
            "pad modes and light show choices are listed"
        );
        let dir = std::env::temp_dir().join(format!("cratedeck_export_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Exported.midi.xml"), &ex.xml).unwrap();
        std::fs::write(dir.join(&ex.script_name), &ex.script).unwrap();
        // The script loads in the engine without an error (trial run).
        let d2 = dir.clone();
        let pr = crate::probe::probe(&ex.xml, move |n| std::fs::read_to_string(d2.join(n)).ok())
            .unwrap();
        assert!(pr.passed(), "{pr:?}");
        // Re-import: the recording gives the same actions as the native mapping.
        let messages = recording(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/midi/starlight-reference.rec"
        ));
        let mut nr = midi::compiled::Router::new(native, |t| Some(t.to_string()));
        let mut ns = [false; 5];
        let a: Vec<Vec<Ev>> = messages
            .iter()
            .map(|m| native_events(&mut nr, m, &mut ns))
            .collect();
        let imported = midi::mixxx::import(&midi::mixxx::parse_xml(&ex.xml).unwrap());
        let mut mr = midi::compiled::Router::new(imported.mapping, |t| Some(t.to_string()));
        let backend = SharedRec::default();
        let probe = backend.clone();
        let d3 = dir.clone();
        let mut runner = Runner::start(
            &ex.xml,
            move |n| std::fs::read_to_string(d3.join(n)).ok(),
            backend,
        )
        .unwrap();
        runner.tick(Instant::now());
        probe.0.borrow_mut().ev.clear();
        let mut ms = [false; 5];
        let mut b = Vec::new();
        for m in &messages {
            let mut evs = native_events(&mut mr, m, &mut ms);
            runner.message(m);
            evs.append(&mut probe.0.borrow_mut().ev);
            b.push(evs);
        }
        // Differences, each with its reason.
        let allowed: HashMap<usize, &str> = [
            (27, "Shift + jog: scratchTick x4 instead of jog_seek"),
            (
                34,
                "loop pad: no counterpart in Mixxx XML (listed in the losses)",
            ),
            (
                35,
                "loop pad: no counterpart in Mixxx XML (listed in the losses)",
            ),
            (36, "FX pad: no counterpart (listed in the losses)"),
            (37, "FX pad: no counterpart (listed in the losses)"),
            (
                41,
                "Shift + hot cue pad: Mixxx has no shifted hot cue pad here (activates)",
            ),
            (
                42,
                "Shift + hot cue pad: Mixxx has no shifted hot cue pad here (activates)",
            ),
            (43, "Shift FX pad: no counterpart (listed in the losses)"),
            (44, "Shift FX pad: no counterpart (listed in the losses)"),
        ]
        .into_iter()
        .collect();
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            if x != y {
                assert!(
                    allowed.contains_key(&i),
                    "message {i} differs unexplained:
 native {x:?}
 export {y:?}"
                );
            }
        }
        assert!(a.iter().zip(&b).filter(|(x, y)| x == y).count() >= 32);
        assert!(
            ex.losses.iter().any(|l| l.contains("pad")),
            "{:?}",
            ex.losses
        );
    }
}

/// HID: synthetic reports through a real Mixxx HID script.
#[cfg(test)]
mod hid_tests {
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/mixxx/");

    /// Records the wheel ticks with their time (ms).
    #[derive(Clone, Default)]
    struct Ticks(Rc<RefCell<TickLog>>);

    #[derive(Default)]
    struct TickLog {
        now_ms: u64,
        ticks: Vec<(u64, f64)>,
        on: Vec<u64>,
        off: Vec<u64>,
        hid_out: usize,
    }

    impl Backend for Ticks {
        fn button(&mut self, _t: &str, _p: bool) {}
        fn absolute(&mut self, _t: &str, _v: f64) {}
        fn relative(&mut self, _t: &str, _s: i32) {}
        fn get(&mut self, _g: &str, _k: &str) -> Option<f64> {
            None
        }
        fn scratch_enable(&mut self, _d: u32, _i: f64, _r: f64, _a: f64, _b: f64) {
            let mut l = self.0.borrow_mut();
            let t = l.now_ms;
            l.on.push(t);
        }
        fn scratch_tick(&mut self, _d: u32, t: f64) {
            let mut l = self.0.borrow_mut();
            let now = l.now_ms;
            l.ticks.push((now, t));
        }
        fn scratch_disable(&mut self, _d: u32) {
            let mut l = self.0.borrow_mut();
            let t = l.now_ms;
            l.off.push(t);
        }
        fn is_scratching(&mut self, _d: u32) -> bool {
            false
        }
        fn brake(&mut self, _d: u32, _o: bool) {}
        fn spinback(&mut self, _d: u32, _o: bool) {}
        fn soft_start(&mut self, _d: u32, _o: bool) {}
        fn soft_takeover(&mut self, _g: &str, _k: &str, _o: bool) {}
        fn soft_takeover_ignore_next(&mut self, _g: &str, _k: &str) {}
        fn send_midi(&mut self, _b: &[u8]) {}
        fn send_hid(&mut self, _k: crate::HidReport, _id: u8, _d: &[u8]) {
            self.0.borrow_mut().hid_out += 1;
        }
        fn get_hid(&mut self, _k: crate::HidReport, _id: u8) -> Vec<u8> {
            vec![0; 64]
        }
        fn log(&mut self, _t: &str) {}
    }

    /// An S2 MK3 input report (id 1): wheel of deck A at offset 0x0C as
    /// `time(22 bit) << 10 | position(10 bit)`, touch bit at 0x08.
    fn report(touch: bool, time: u32, pos: u32) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0] = 1;
        if touch {
            r[8] |= 0x40;
        }
        let v = ((time & 0x3F_FFFF) << 10) | (pos & 0x3FF);
        r[0x0C..0x10].copy_from_slice(&v.to_le_bytes());
        r
    }

    /// Plays `secs` of wheel movement (`ticks_per_report` per 10 ms report,
    /// time counter in 10 µs units, counters overflowing) and returns the
    /// log. The script thread ticks every millisecond.
    fn spin(secs: u64, ticks_per_report: i32, start_time: u32, start_pos: u32) -> TickLog {
        let xml = std::fs::read_to_string(format!("{DIR}Traktor Kontrol S2 MK3.hid.xml")).unwrap();
        let log = Ticks::default();
        let mut run = Runner::start(
            &xml,
            |n| std::fs::read_to_string(format!("{DIR}{n}")).ok(),
            log.clone(),
        )
        .expect("the S2 MK3 script starts");
        let t0 = Instant::now();
        let (mut time, mut pos) = (start_time, start_pos as i32);
        // Hand on, wheel still.
        run.hid(&report(true, time, pos as u32));
        for ms in 1..=secs * 1000 {
            log.0.borrow_mut().now_ms = ms;
            if ms % 10 == 0 {
                time = time.wrapping_add(1000) & 0x3F_FFFF;
                pos = (pos + ticks_per_report).rem_euclid(1024);
                run.hid(&report(true, time, pos as u32));
            }
            run.tick(t0 + Duration::from_millis(ms));
        }
        // Hand off: the wheel is released and the script lets go.
        log.0.borrow_mut().now_ms = secs * 1000 + 1;
        run.hid(&report(false, time, pos as u32));
        for ms in secs * 1000 + 1..=secs * 1000 + 400 {
            log.0.borrow_mut().now_ms = ms;
            run.tick(t0 + Duration::from_millis(ms));
        }
        let l = log.0.borrow();
        TickLog {
            now_ms: l.now_ms,
            ticks: l.ticks.clone(),
            on: l.on.clone(),
            off: l.off.clone(),
            hid_out: l.hid_out,
        }
    }

    /// Ticks per 20 ms window between `from` and `to` ms.
    fn windows(l: &TickLog, from: u64, to: u64) -> Vec<f64> {
        (from..to)
            .step_by(20)
            .map(|w| {
                l.ticks
                    .iter()
                    .filter(|(t, _)| *t > w && *t <= w + 20)
                    .map(|(_, n)| n)
                    .sum()
            })
            .collect()
    }

    #[test]
    fn a_wheel_with_overflowing_counters_scratches_evenly() {
        // 8 wheel steps per 10 ms = 800 steps/s = 2.4x playing speed; the
        // 22-bit time counter wraps after 0.5 s, the 10-bit position often.
        let l = spin(2, 8, 0x40_0000 - 50_000, 1000);
        assert_eq!(l.on.len(), 1, "scratch switched on once");
        assert_eq!(l.off.len(), 1, "and off after the release");
        let w = windows(&l, 100, 1900);
        let mean = w.iter().sum::<f64>() / w.len() as f64;
        // 2.4 audio seconds per second at 3 ms per tick = 800 ticks/s = 16 per 20 ms.
        assert!((mean - 16.0).abs() < 1.0, "mean {mean}");
        let (lo, hi) = w
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(
            lo > mean * 0.7 && hi < mean * 1.3,
            "uneven: {lo} … {hi} around {mean}"
        );
    }

    #[test]
    fn a_backwards_wheel_scratches_backwards_evenly() {
        let l = spin(1, -8, 100, 5);
        let w = windows(&l, 100, 900);
        let mean = w.iter().sum::<f64>() / w.len() as f64;
        assert!((mean + 16.0).abs() < 1.0, "mean {mean}");
    }

    #[test]
    fn a_very_fast_wheel_does_not_stutter() {
        // 100 steps per 10 ms: counter deltas near the wrap limit.
        let l = spin(1, 100, 1234, 0);
        let w = windows(&l, 100, 900);
        let mean = w.iter().sum::<f64>() / w.len() as f64;
        assert!(mean > 100.0, "mean {mean}");
        assert!(w.iter().all(|x| *x > mean * 0.7), "{w:?}");
    }

    /// A synthetic recording like a real S2 MK3 would give: touch, 1.5 s of
    /// wheel at 8 steps per 10 ms with overflowing counters, release.
    fn synthetic_recording() -> hid_ctl::rec::Recording {
        let mut rec = hid_ctl::rec::Recording {
            device: "17cc:1710 Traktor Kontrol S2 MK3 (synthetic)".into(),
            reports: Vec::new(),
        };
        let (mut time, mut pos) = (0x40_0000u32 - 30_000, 1000i32);
        rec.reports.push((0, report(true, time, pos as u32)));
        for k in 1..=150u64 {
            time = time.wrapping_add(1000) & 0x3F_FFFF;
            pos = (pos + 8).rem_euclid(1024);
            rec.reports.push((k * 10, report(true, time, pos as u32)));
        }
        rec.reports.push((1501, report(false, time, pos as u32)));
        rec
    }

    /// Feed a recording to the script like the device thread would.
    fn replay(rec: &hid_ctl::rec::Recording) -> TickLog {
        let xml = std::fs::read_to_string(format!("{DIR}Traktor Kontrol S2 MK3.hid.xml")).unwrap();
        let log = Ticks::default();
        let mut run = Runner::start(
            &xml,
            |n| std::fs::read_to_string(format!("{DIR}{n}")).ok(),
            log.clone(),
        )
        .expect("the S2 MK3 script starts");
        let t0 = Instant::now();
        let mut next = 0;
        for ms in 0..rec.duration_ms() + 400 {
            log.0.borrow_mut().now_ms = ms;
            while next < rec.reports.len() && rec.reports[next].0 <= ms {
                run.hid(&rec.reports[next].1);
                next += 1;
            }
            run.tick(t0 + Duration::from_millis(ms));
        }
        let l = log.0.borrow();
        TickLog {
            now_ms: l.now_ms,
            ticks: l.ticks.clone(),
            on: l.on.clone(),
            off: l.off.clone(),
            hid_out: l.hid_out,
        }
    }

    const RECORDING: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/hid/s2-mk3-synthetic.hidrec"
    );

    /// Regenerate the checked-in recording:
    /// `cargo test -p mixxx-script write_synthetic_recording -- --ignored`
    #[test]
    #[ignore]
    fn write_synthetic_recording() {
        std::fs::write(RECORDING, synthetic_recording().to_text()).unwrap();
    }

    #[test]
    fn a_recording_plays_through_script_and_host() {
        let rec = hid_ctl::rec::Recording::parse(&std::fs::read_to_string(RECORDING).unwrap());
        assert_eq!(rec, synthetic_recording(), "the file is the generated one");
        let l = replay(&rec);
        assert_eq!(l.on.len(), 1);
        let w = windows(&l, 100, 1400);
        let mean = w.iter().sum::<f64>() / w.len() as f64;
        assert!((mean - 16.0).abs() < 1.0, "mean {mean}");
        assert!(
            w.iter().all(|x| *x > mean * 0.7 && *x < mean * 1.3),
            "{w:?}"
        );
    }
    #[test]
    fn many_tiny_ticks_are_bundled_per_millisecond() {
        let l = spin(1, 1, 0, 0);
        // 1 step per 10 ms = 100 steps/s: fewer than one tick per ms is
        // sent as single ticks, never more than one call per millisecond.
        let mut per_ms = std::collections::HashMap::new();
        for (t, _) in &l.ticks {
            *per_ms.entry(*t).or_insert(0) += 1;
        }
        assert!(
            per_ms.values().all(|n| *n <= 1),
            "more than one call in a millisecond"
        );
    }
}
