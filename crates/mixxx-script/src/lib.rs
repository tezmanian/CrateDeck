//! # mixxx-script
//!
//! Runs the JavaScript of Mixxx controller mappings in an embedded QuickJS
//! engine, behind the part of Mixxx's script interface that mappings use
//! (`engine.*`, `midi.*`, `print`, `console`).
//!
//! * **no file system, network or processes** – QuickJS comes without the
//!   `std`/`os` modules; `engine.include` only asks the [`Host`] for a file
//!   of the mapping,
//! * **time limit per call** (default 20 ms; loading and `init()` get a
//!   longer one) and a **memory limit**: a script that hangs or runs wild is
//!   stopped and the call fails; the host program goes on,
//! * a function that is not rebuilt throws a clear error ("Mixxx-Funktion
//!   engine.X wird nicht unterstützt") and is listed in
//!   [`Script::unsupported`],
//! * connections (`engine.makeConnection`) and timers run on the thread
//!   that calls [`Script::poll`] / [`Script::tick`].
//!
//! Everything runs on the thread that owns the [`Script`], never in the
//! audio callback.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::convert::Coerced;
use rquickjs::function::Opt;
use rquickjs::{Context, Ctx, Function, Object, Persistent, Runtime, Value};

pub mod bridge;
pub mod probe;

/// Shared Mixxx libraries (unchanged, with their licence headers).
pub const COMMON_SCRIPTS: &str =
    include_str!("../../../mappings/mixxx/lib/common-controller-scripts.js");
/// Components JS.
pub const MIDI_COMPONENTS: &str =
    include_str!("../../../mappings/mixxx/lib/midi-components-0.0.js");
/// lodash as Mixxx ships it.
pub const LODASH: &str = include_str!("../../../mappings/mixxx/lib/lodash.mixxx.js");

/// The shared library a script file name stands for.
pub fn library(name: &str) -> Option<&'static str> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base {
        "common-controller-scripts.js" => Some(COMMON_SCRIPTS),
        "midi-components-0.0.js" => Some(MIDI_COMPONENTS),
        "lodash.mixxx.js" => Some(LODASH),
        _ => None,
    }
}

/// What a script can reach of the program. Methods with a default do
/// nothing (or fall back to the plain value) – a host implements what it has.
pub trait Host {
    /// `engine.getValue(group, key)`.
    fn get_value(&mut self, group: &str, key: &str) -> f64;
    /// `engine.setValue(group, key, value)`.
    fn set_value(&mut self, group: &str, key: &str, value: f64);
    /// `engine.getParameter` (0..1).
    fn get_parameter(&mut self, group: &str, key: &str) -> f64 {
        self.get_value(group, key)
    }
    /// `engine.setParameter` (0..1).
    fn set_parameter(&mut self, group: &str, key: &str, value: f64) {
        self.set_value(group, key, value)
    }
    /// `engine.getDefaultValue`.
    fn default_value(&mut self, _group: &str, _key: &str) -> f64 {
        0.0
    }
    /// `midi.sendShortMsg(status, data1, data2)`.
    fn send_short(&mut self, status: u8, d1: u8, d2: u8);
    /// `midi.sendSysexMsg(bytes, length)`.
    fn send_sysex(&mut self, bytes: &[u8]);
    /// `engine.log` / `print`.
    fn log(&mut self, text: &str);
    /// `engine.softTakeover(group, key, on)`.
    fn soft_takeover(&mut self, _group: &str, _key: &str, _on: bool) {}
    /// `engine.softTakeoverIgnoreNextValue(group, key)`.
    fn soft_takeover_ignore_next(&mut self, _group: &str, _key: &str) {}
    /// `engine.scratchEnable(deck, intervalsPerRev, rpm, alpha, beta, ramp)`.
    fn scratch_enable(&mut self, _deck: u32, _intervals: f64, _rpm: f64, _alpha: f64, _beta: f64) {}
    /// `engine.scratchTick(deck, ticks)`.
    fn scratch_tick(&mut self, _deck: u32, _ticks: f64) {}
    /// `engine.scratchDisable(deck, ramp)`.
    fn scratch_disable(&mut self, _deck: u32) {}
    /// `engine.isScratching(deck)`.
    fn is_scratching(&mut self, _deck: u32) -> bool {
        false
    }
    /// `engine.brake(deck, activate, factor, rate)`.
    fn brake(&mut self, _deck: u32, _on: bool) {}
    /// `engine.spinback(deck, activate, factor, rate)`.
    fn spinback(&mut self, _deck: u32, _on: bool) {}
    /// `engine.softStart(deck, activate, factor)`.
    fn soft_start(&mut self, _deck: u32, _on: bool) {}
    /// A file of the mapping for `engine.include`.
    fn include_source(&mut self, _name: &str) -> Option<String> {
        None
    }
}

/// Limits of one script.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Longest time one call (a handler, a timer, a connection) may take.
    pub call_time: Duration,
    /// Longest time loading a file or `init()` may take.
    pub load_time: Duration,
    /// Memory the engine may use (bytes).
    pub memory: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            call_time: Duration::from_millis(20),
            load_time: Duration::from_secs(3),
            memory: 64 * 1024 * 1024,
        }
    }
}

/// Errors of a call.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// The script threw an error.
    #[error("Skriptfehler: {0}")]
    Js(String),
    /// The call took longer than the limit and was stopped.
    #[error("Das Skript brauchte zu lange und wurde gestoppt")]
    TooSlow,
}

struct Timer {
    id: u32,
    every: Duration,
    next: Instant,
    once: bool,
    callback: Persistent<Function<'static>>,
}

struct Conn {
    id: u32,
    group: String,
    key: String,
    callback: Persistent<Function<'static>>,
    last: Option<f64>,
    next_allowed: Instant,
}

#[derive(Default)]
struct Shared {
    timers: Vec<Timer>,
    next_timer: u32,
    conns: Vec<Conn>,
    next_conn: u32,
    unsupported: Vec<String>,
}

/// Shortest time between two callbacks of one connection (about 60 Hz).
pub const CONNECTION_INTERVAL: Duration = Duration::from_millis(16);

/// A script engine for one mapping.
pub struct Script {
    // Field order: the context goes before the runtime.
    ctx: Context,
    _rt: Runtime,
    host: Rc<RefCell<dyn Host>>,
    shared: Rc<RefCell<Shared>>,
    deadline: Rc<RefCell<Instant>>,
    limits: Limits,
}

fn describe(ctx: &Ctx<'_>, e: rquickjs::Error) -> String {
    if matches!(e, rquickjs::Error::Exception) {
        let v = ctx.catch();
        if let Some(o) = v.as_object() {
            let msg: String = o.get("message").unwrap_or_default();
            if !msg.is_empty() {
                return msg;
            }
        }
        return format!("{v:?}");
    }
    e.to_string()
}

/// Run code like Mixxx does: not in strict mode (mappings assign to undeclared
/// variables and use old syntax).
fn sloppy<'js, T: rquickjs::FromJs<'js>>(
    ctx: &Ctx<'js>,
    src: impl Into<Vec<u8>>,
) -> rquickjs::Result<T> {
    let mut o = rquickjs::context::EvalOptions::default();
    o.strict = false;
    ctx.eval_with_options(src, o)
}

/// Resolve `Prefix.func` or a Components path like
/// `Prefix.deck[0].playButton.input` from the globals: the part before the
/// last dot is evaluated (it becomes `this`), the last part is the function.
fn resolve<'js>(ctx: &Ctx<'js>, path: &str) -> rquickjs::Result<(Value<'js>, Function<'js>)> {
    let (parent, name) = path.rsplit_once('.').unwrap_or(("", path));
    let this: Value = if parent.is_empty() {
        ctx.globals().into_value()
    } else {
        sloppy::<Value>(ctx, format!("({parent})"))?
    };
    let f: Value = this
        .as_object()
        .ok_or_else(|| rquickjs::Error::new_from_js("value", "object"))?
        .get(name)?;
    let f = f
        .as_function()
        .ok_or_else(|| rquickjs::Error::new_from_js("value", "function"))?
        .clone();
    Ok((this, f))
}

impl Drop for Script {
    fn drop(&mut self) {
        // Saved JS values must go before the runtime does.
        let mut s = self.shared.borrow_mut();
        s.timers.clear();
        s.conns.clear();
    }
}

impl Script {
    /// A new engine with the Mixxx interface connected to `host`.
    pub fn new(host: Rc<RefCell<dyn Host>>, limits: Limits) -> Result<Self, ScriptError> {
        let rt = Runtime::new().map_err(|e| ScriptError::Js(e.to_string()))?;
        rt.set_memory_limit(limits.memory);
        rt.set_max_stack_size(1024 * 1024);
        let deadline = Rc::new(RefCell::new(Instant::now() + limits.load_time));
        let d = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > *d.borrow())));
        let ctx = Context::full(&rt).map_err(|e| ScriptError::Js(e.to_string()))?;
        let shared = Rc::new(RefCell::new(Shared::default()));
        let (h, sh) = (host.clone(), shared.clone());
        ctx.with(|ctx| -> Result<(), rquickjs::Error> {
            let g = ctx.globals();
            // Nothing that reaches outside.
            for name in ["require", "std", "os", "process", "fetch", "XMLHttpRequest"] {
                g.remove(name).ok();
            }
            let engine = Object::new(ctx.clone())?;
            macro_rules! reg {
                ($obj:expr, $name:expr, $f:expr) => {
                    $obj.set($name, Function::new(ctx.clone(), $f)?)?
                };
            }
            let hh = h.clone();
            reg!(engine, "getValue", move |g: String, k: String| -> f64 {
                hh.borrow_mut().get_value(&g, &k)
            });
            let hh = h.clone();
            reg!(engine, "setValue", move |g: String, k: String, v: Coerced<f64>| {
                hh.borrow_mut().set_value(&g, &k, v.0)
            });
            let hh = h.clone();
            reg!(engine, "getParameter", move |g: String, k: String| -> f64 {
                hh.borrow_mut().get_parameter(&g, &k)
            });
            let hh = h.clone();
            reg!(engine, "setParameter", move |g: String, k: String, v: Coerced<f64>| {
                hh.borrow_mut().set_parameter(&g, &k, v.0)
            });
            reg!(engine, "getParameterForValue", |_g: Coerced<String>, _k: Coerced<String>, v: Coerced<f64>| -> f64 { v.0 });
            let hh = h.clone();
            reg!(engine, "getDefaultValue", move |g: String, k: String| -> f64 {
                hh.borrow_mut().default_value(&g, &k)
            });
            let hh = h.clone();
            reg!(engine, "reset", move |g: String, k: String| {
                let d = hh.borrow_mut().default_value(&g, &k);
                hh.borrow_mut().set_value(&g, &k, d)
            });
            reg!(engine, "getSetting", |_n: String| -> Option<String> { None });
            let hh = h.clone();
            let log = Function::new(ctx.clone(), move |t: rquickjs::function::Rest<Coerced<String>>| {
                hh.borrow_mut().log(&t.0.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" "))
            })?;
            engine.set("log", log.clone())?;
            g.set("print", log.clone())?;
            let console = Object::new(ctx.clone())?;
            for n in ["log", "warn", "error", "info", "debug"] {
                console.set(n, log.clone())?;
            }
            g.set("console", console)?;
            // Soft takeover and scratching go to the host.
            let hh = h.clone();
            reg!(engine, "softTakeover", move |g: String, k: String, on: Coerced<bool>| {
                hh.borrow_mut().soft_takeover(&g, &k, on.0)
            });
            let hh = h.clone();
            reg!(engine, "softTakeoverIgnoreNextValue", move |g: String, k: String| {
                hh.borrow_mut().soft_takeover_ignore_next(&g, &k)
            });
            let hh = h.clone();
            reg!(
                engine,
                "scratchEnable",
                move |deck: u32, iv: Coerced<f64>, rpm: Coerced<f64>, alpha: Coerced<f64>, beta: Coerced<f64>, _ramp: Opt<Coerced<bool>>| {
                    hh.borrow_mut().scratch_enable(deck, iv.0, rpm.0, alpha.0, beta.0)
                }
            );
            let hh = h.clone();
            reg!(engine, "scratchTick", move |deck: u32, t: Coerced<f64>| {
                hh.borrow_mut().scratch_tick(deck, t.0)
            });
            let hh = h.clone();
            reg!(engine, "scratchDisable", move |deck: u32, _ramp: Opt<Coerced<bool>>| {
                hh.borrow_mut().scratch_disable(deck)
            });
            let hh = h.clone();
            reg!(engine, "isScratching", move |deck: u32| -> bool {
                hh.borrow_mut().is_scratching(deck)
            });
            let hh = h.clone();
            reg!(engine, "brake", move |deck: u32, on: Coerced<bool>, _f: Opt<Coerced<f64>>, _r: Opt<Coerced<f64>>| {
                hh.borrow_mut().brake(deck, on.0)
            });
            let hh = h.clone();
            reg!(engine, "spinback", move |deck: u32, on: Coerced<bool>, _f: Opt<Coerced<f64>>, _r: Opt<Coerced<f64>>| {
                hh.borrow_mut().spinback(deck, on.0)
            });
            let hh = h.clone();
            reg!(engine, "softStart", move |deck: u32, on: Coerced<bool>, _f: Opt<Coerced<f64>>| {
                hh.borrow_mut().soft_start(deck, on.0)
            });
            // Output.
            let midi = Object::new(ctx.clone())?;
            let hh = h.clone();
            reg!(midi, "sendShortMsg", move |s: u8, a: u8, b: u8| {
                hh.borrow_mut().send_short(s, a, b)
            });
            let hh = h.clone();
            reg!(midi, "sendSysexMsg", move |data: Vec<u8>, _len: Opt<Coerced<f64>>| {
                hh.borrow_mut().send_sysex(&data)
            });
            // Connections: Rust primitives, the Mixxx-shaped functions are
            // defined in JavaScript on top of them (see below).
            let (s1, hh) = (sh.clone(), h.clone());
            g.set(
                "__connect",
                Function::new(ctx.clone(), move |group: String, key: String, cb: Function<'_>| -> u32 {
                    let ctx = cb.ctx().clone();
                    let cur = hh.borrow_mut().get_value(&group, &key);
                    let mut s = s1.borrow_mut();
                    s.next_conn += 1;
                    let id = s.next_conn;
                    s.conns.push(Conn {
                        id,
                        group,
                        key,
                        callback: Persistent::save(&ctx, cb),
                        last: Some(cur),
                        next_allowed: Instant::now(),
                    });
                    id
                })?,
            )?;
            let s2 = sh.clone();
            g.set(
                "__disconnect",
                Function::new(ctx.clone(), move |id: u32| -> bool {
                    s2.borrow_mut().conns.retain(|c| c.id != id);
                    true
                })?,
            )?;
            let s2 = sh.clone();
            g.set(
                "__disconnect_control",
                Function::new(ctx.clone(), move |g: String, k: String| {
                    s2.borrow_mut().conns.retain(|c| !(c.group == g && c.key == k));
                })?,
            )?;
            let s2 = sh.clone();
            g.set(
                "__is_connected",
                Function::new(ctx.clone(), move |id: u32| -> bool {
                    s2.borrow().conns.iter().any(|c| c.id == id)
                })?,
            )?;
            // __trigger(id | null, group, key): callbacks now with the value.
            let (s3, hh) = (sh.clone(), h.clone());
            g.set(
                "__trigger",
                Function::new(
                    ctx.clone(),
                    move |ctx: Ctx<'_>, id: Option<u32>, g: String, k: String| -> rquickjs::Result<()> {
                        let cbs: Vec<Persistent<Function<'static>>> = s3
                            .borrow()
                            .conns
                            .iter()
                            .filter(|c| match id {
                                Some(i) => c.id == i,
                                None => c.group == g && c.key == k,
                            })
                            .map(|c| c.callback.clone())
                            .collect();
                        let v = hh.borrow_mut().get_value(&g, &k);
                        for cb in cbs {
                            cb.restore(&ctx)?.call::<_, ()>((v, g.clone(), k.clone()))?;
                        }
                        Ok(())
                    },
                )?,
            )?;
            // Timers: the callback is a function or a string of code.
            let s4 = sh.clone();
            reg!(
                engine,
                "beginTimer",
                move |ms: Coerced<f64>, cb: Value<'_>, once: Opt<Coerced<bool>>| -> rquickjs::Result<u32> {
                    let ctx = cb.ctx().clone();
                    let f = match cb.as_function() {
                        Some(f) => f.clone(),
                        None => {
                            let code: String = cb.get()?;
                            sloppy::<Function>(&ctx, format!("(function(){{ {code} }})"))?
                        }
                    };
                    let mut s = s4.borrow_mut();
                    s.next_timer += 1;
                    let id = s.next_timer;
                    let every = Duration::from_millis(if ms.0.is_finite() { ms.0.max(1.0) as u64 } else { 1 });
                    s.timers.push(Timer {
                        id,
                        every,
                        next: Instant::now() + every,
                        once: once.0.is_some_and(|c| c.0),
                        callback: Persistent::save(&ctx, f),
                    });
                    Ok(id)
                }
            );
            let s5 = sh.clone();
            reg!(engine, "stopTimer", move |id: Coerced<f64>| {
                s5.borrow_mut().timers.retain(|t| t.id != id.0 as u32);
            });
            // engine.include(file): a file of the mapping or a shared library.
            let hh = h.clone();
            reg!(engine, "include", move |ctx: Ctx<'_>, name: String| -> rquickjs::Result<()> {
                let src = hh
                    .borrow_mut()
                    .include_source(&name)
                    .or_else(|| library(&name).map(str::to_string));
                match src {
                    Some(s) => sloppy::<()>(&ctx, s),
                    None => Err(rquickjs::Exception::throw_message(
                        &ctx,
                        &format!("engine.include: Datei {name} nicht gefunden"),
                    )),
                }
            });
            // Anything else of `engine` fails loudly and is listed.
            let s6 = sh.clone();
            g.set(
                "__missing",
                Function::new(ctx.clone(), move |name: String| {
                    let mut s = s6.borrow_mut();
                    if !s.unsupported.contains(&name) {
                        s.unsupported.push(name);
                    }
                })?,
            )?;
            g.set("engine", engine)?;
            g.set("midi", midi)?;
            ctx.eval::<(), _>(
                "(function () { \
                   function fn_of(cb) { \
                     if (typeof cb === 'function') return cb; \
                     const name = String(cb); \
                     return function () { return name.split('.').reduce((o, p) => o[p], globalThis).apply(this, arguments); }; } \
                   const make = function (g, k, cb) { \
                     const id = __connect(g, k, fn_of(cb)); \
                     return { id: id, group: g, key: k, \
                       disconnect: function () { return __disconnect(id); }, \
                       trigger: function () { return __trigger(id, g, k); }, \
                       isConnected: function () { return __is_connected(id); } }; }; \
                   engine.makeConnection = make; \
                   engine.makeUnbufferedConnection = make; \
                   engine.connectControl = function (g, k, cb, off) { \
                     if (off) { __disconnect_control(g, k); return true; } \
                     make(g, k, cb); return true; }; \
                   engine.trigger = function (g, k) { __trigger(null, g, k); }; \
                   ['getValue','getParameter','getDefaultValue','reset','softTakeoverIgnoreNextValue'].forEach(function (n) { \
                     const f = engine[n]; engine[n] = function (g, k) { return f(String(g), String(k)); }; }); \
                   ['setValue','setParameter'].forEach(function (n) { \
                     const f = engine[n]; engine[n] = function (g, k, v) { return f(String(g), String(k), Number(v)); }; }); \
                   (function () { const f = engine.softTakeover; engine.softTakeover = function (g, k, on) { return f(String(g), String(k), !!on); }; })(); \
                   ['scratchTick','scratchDisable','isScratching','brake','spinback','softStart','scratchEnable'].forEach(function (n) { \
                     const f = engine[n]; engine[n] = function (d) { const a = Array.prototype.slice.call(arguments, 1); return f.apply(engine, [(Number(d) || 0) >>> 0].concat(a)); }; }); \
                   (function () { const f = midi.sendShortMsg; midi.sendShortMsg = function (s, a, b) { return f(s & 255, a & 255, b & 255); }; \
                     const g = midi.sendSysexMsg; midi.sendSysexMsg = function (d, n) { return g(Array.prototype.map.call(d, function (x) { return x & 255; }), n); }; })(); \
                   [['engine', engine], ['midi', midi]].forEach(function (p) { \
                     Object.keys(p[1]).forEach(function (n) { const f = p[1][n]; if (typeof f !== 'function') return; \
                       p[1][n] = function () { try { return f.apply(this, arguments); } catch (e) { \
                         if (e && typeof e.message === 'string' && e.message.indexOf(' [') < 0) e.message += ' [' + p[0] + '.' + n + ']'; throw e; } }; }); }); \
                   globalThis.ColorMapper = function (palette) { this.palette = palette; }; \
                   globalThis.ColorMapper.prototype.getNearestColor = function (c) { \
                     const keys = Object.keys(this.palette || {}); let best = null, bd = Infinity; \
                     const rgb = function (v) { return [(v >> 16) & 255, (v >> 8) & 255, v & 255]; }; const t = rgb(c); \
                     for (const k of keys) { const p = rgb(Number(k)); const d = (p[0]-t[0])*(p[0]-t[0]) + (p[1]-t[1])*(p[1]-t[1]) + (p[2]-t[2])*(p[2]-t[2]); if (d < bd) { bd = d; best = k; } } \
                     return best === null ? c : Number(best); }; \
                   globalThis.ColorMapper.prototype.getValueForNearestColor = function (c) { \
                     const n = this.getNearestColor(c); return (this.palette || {})[n]; }; \
                   })();",
            )?;
            ctx.eval::<(), _>(
                "globalThis.engine = new Proxy(globalThis.engine, { get(t, k) { \
                   if (k in t) return t[k]; \
                   if (typeof k !== 'string') return undefined; \
                   return function () { __missing('engine.' + k); \
                     throw new Error('Mixxx-Funktion engine.' + k + ' wird nicht unterstützt'); }; } });",
            )?;
            Ok(())
        })
        .map_err(|e| ScriptError::Js(e.to_string()))?;
        Ok(Self {
            ctx,
            _rt: rt,
            host,
            shared,
            deadline,
            limits,
        })
    }

    fn guarded<T>(
        &self,
        limit: Duration,
        f: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<T>,
    ) -> Result<T, ScriptError> {
        *self.deadline.borrow_mut() = Instant::now() + limit;
        let slow = || *self.deadline.borrow() < Instant::now();
        self.ctx.with(|ctx| {
            f(ctx.clone()).map_err(|e| {
                let text = describe(&ctx, e);
                if slow() || text.contains("interrupted") {
                    ScriptError::TooSlow
                } else {
                    ScriptError::Js(text)
                }
            })
        })
    }

    /// Run script source (a mapping's file); may take the longer load time.
    pub fn eval(&self, source: &str) -> Result<(), ScriptError> {
        self.guarded(self.limits.load_time, |ctx| sloppy::<()>(&ctx, source))
    }

    /// Does the global function `path` (`Prefix.func`) exist?
    pub fn has_function(&self, path: &str) -> bool {
        self.ctx.with(|ctx| resolve(&ctx, path).is_ok())
    }

    fn call_with(&self, limit: Duration, path: &str, args: &[f64]) -> Result<(), ScriptError> {
        let args = args.to_vec();
        let path = path.to_string();
        self.guarded(limit, move |ctx| {
            let (this, f) = resolve(&ctx, &path)?;
            let mut a = rquickjs::function::Args::new(ctx.clone(), args.len());
            a.this(this)?;
            for v in args {
                a.push_arg(v)?;
            }
            f.call_arg::<()>(a)
        })
    }

    /// Call a global function with numbers (`Prefix.handler`, …).
    pub fn call(&self, path: &str, args: &[f64]) -> Result<(), ScriptError> {
        self.call_with(self.limits.call_time, path, args)
    }

    /// Call `init(id, debugging)`-like functions: the longer load time.
    pub fn call_init(&self, path: &str, id: &str) -> Result<(), ScriptError> {
        let (path, id) = (path.to_string(), id.to_string());
        self.guarded(self.limits.load_time, move |ctx| {
            let (this, f) = resolve(&ctx, &path)?;
            let mut a = rquickjs::function::Args::new(ctx.clone(), 2);
            a.this(this)?;
            a.push_arg(id)?;
            a.push_arg(false)?;
            f.call_arg::<()>(a)
        })
    }

    /// Call a handler with the values of a MIDI message
    /// `(channel, control, value, status, group)`.
    pub fn call_handler(
        &self,
        path: &str,
        channel: u8,
        control: u8,
        value: u8,
        status: u8,
        group: &str,
    ) -> Result<(), ScriptError> {
        let (path, group) = (path.to_string(), group.to_string());
        self.guarded(self.limits.call_time, move |ctx| {
            let (this, f) = resolve(&ctx, &path)?;
            let mut a = rquickjs::function::Args::new(ctx.clone(), 5);
            a.this(this)?;
            a.push_arg(channel)?;
            a.push_arg(control)?;
            a.push_arg(value)?;
            a.push_arg(status)?;
            a.push_arg(group)?;
            f.call_arg::<()>(a)
        })
    }

    /// Fire the timers that are due at `now` (call regularly, about every
    /// millisecond). A failing timer is stopped and its error returned.
    pub fn tick(&self, now: Instant) -> Result<(), ScriptError> {
        let due: Vec<(u32, Persistent<Function<'static>>)> = {
            let mut s = self.shared.borrow_mut();
            let mut v = Vec::new();
            for t in s.timers.iter_mut().filter(|t| t.next <= now) {
                t.next = now + t.every;
                v.push((t.id, t.callback.clone()));
            }
            let once: Vec<u32> = s
                .timers
                .iter()
                .filter(|t| t.once && v.iter().any(|(i, _)| *i == t.id))
                .map(|t| t.id)
                .collect();
            s.timers.retain(|t| !once.contains(&t.id));
            v
        };
        let mut first_err = None;
        for (id, cb) in due {
            let r = self.guarded(self.limits.call_time, |ctx| {
                cb.restore(&ctx)?.call::<_, ()>(())
            });
            if let Err(e) = r {
                self.shared.borrow_mut().timers.retain(|t| t.id != id);
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Look at the connected controls: for every one whose value changed
    /// since the last look (and at most about 60 times per second each) call
    /// its callback with `(value, group, key)`. The first error is returned
    /// after all connections were served.
    pub fn poll(&self, now: Instant) -> Result<(), ScriptError> {
        let list: Vec<(u32, String, String)> = self
            .shared
            .borrow()
            .conns
            .iter()
            .filter(|c| c.next_allowed <= now)
            .map(|c| (c.id, c.group.clone(), c.key.clone()))
            .collect();
        let mut first_err = None;
        for (id, g, k) in list {
            let v = self.host.borrow_mut().get_value(&g, &k);
            let cb = {
                let mut s = self.shared.borrow_mut();
                let Some(c) = s.conns.iter_mut().find(|c| c.id == id) else {
                    continue;
                };
                if c.last == Some(v) {
                    continue;
                }
                c.last = Some(v);
                c.next_allowed = now + CONNECTION_INTERVAL;
                c.callback.clone()
            };
            let r = self.guarded(self.limits.call_time, |ctx| {
                cb.restore(&ctx)?.call::<_, ()>((v, g.clone(), k.clone()))
            });
            if let Err(e) = r {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Number of running timers.
    pub fn timers(&self) -> usize {
        self.shared.borrow().timers.len()
    }

    /// Number of connected controls.
    pub fn connections(&self) -> usize {
        self.shared.borrow().conns.len()
    }

    /// `engine.*` functions the scripts asked for that are not rebuilt.
    pub fn unsupported(&self) -> Vec<String> {
        self.shared.borrow().unsupported.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Mock {
        values: HashMap<(String, String), f64>,
        short: Vec<(u8, u8, u8)>,
        sysex: Vec<Vec<u8>>,
        logs: Vec<String>,
    }

    impl Host for Mock {
        fn get_value(&mut self, g: &str, k: &str) -> f64 {
            *self.values.get(&(g.into(), k.into())).unwrap_or(&0.0)
        }
        fn set_value(&mut self, g: &str, k: &str, v: f64) {
            self.values.insert((g.into(), k.into()), v);
        }
        fn send_short(&mut self, s: u8, a: u8, b: u8) {
            self.short.push((s, a, b));
        }
        fn send_sysex(&mut self, b: &[u8]) {
            self.sysex.push(b.to_vec());
        }
        fn log(&mut self, t: &str) {
            self.logs.push(t.into());
        }
    }

    fn make() -> (Script, Rc<RefCell<Mock>>) {
        let host = Rc::new(RefCell::new(Mock::default()));
        let s = Script::new(host.clone(), Limits::default()).unwrap();
        (s, host)
    }

    #[test]
    fn scripts_read_write_and_send() {
        let (s, h) = make();
        h.borrow_mut().set_value("[Channel1]", "play", 1.0);
        s.eval(
            "var DJ = {}; \
             DJ.init = function (id, dbg) { engine.setValue('[Channel1]', 'volume', 0.5); \
               midi.sendShortMsg(0x90, 0x0B, engine.getValue('[Channel1]', 'play') * 0x7f); \
               midi.sendSysexMsg([0xF0, 1, 2, 0xF7], 4); engine.log('hi ' + id); }; \
             DJ.onMsg = function (channel, control, value, status, group) { \
               engine.setValue('[Master]', 'crossfader', value / 127); };",
        )
        .unwrap();
        s.call("DJ.init", &[]).unwrap();
        s.call("DJ.onMsg", &[0.0, 7.0, 127.0, 144.0]).unwrap();
        let h = h.borrow();
        assert_eq!(h.values[&("[Channel1]".into(), "volume".into())], 0.5);
        assert_eq!(h.values[&("[Master]".into(), "crossfader".into())], 1.0);
        assert_eq!(h.short, vec![(0x90, 0x0B, 127)]);
        assert_eq!(h.sysex, vec![vec![0xF0, 1, 2, 0xF7]]);
        assert_eq!(h.logs, vec!["hi undefined".to_string()]);
    }

    #[test]
    fn timers_fire_once_or_repeatedly_and_stop() {
        let (s, h) = make();
        s.eval(
            "var n = 0; var id = engine.beginTimer(5, function () { n++; engine.setValue('t', 'n', n); }); \
             engine.beginTimer(5, \"engine.setValue('t', 'once', 1);\", true);",
        )
        .unwrap();
        assert_eq!(s.timers(), 2);
        let t0 = Instant::now();
        s.tick(t0 + Duration::from_millis(6)).unwrap();
        s.tick(t0 + Duration::from_millis(12)).unwrap();
        assert_eq!(h.borrow().values[&("t".into(), "n".into())], 2.0);
        assert_eq!(h.borrow().values[&("t".into(), "once".into())], 1.0);
        assert_eq!(s.timers(), 1, "the one-shot is gone");
        s.eval("engine.stopTimer(id);").unwrap();
        assert_eq!(s.timers(), 0);
    }

    #[test]
    fn an_endless_loop_is_stopped_and_the_engine_goes_on() {
        let host = Rc::new(RefCell::new(Mock::default()));
        let h = host.clone();
        let s = Script::new(
            host,
            Limits {
                load_time: Duration::from_millis(100),
                ..Default::default()
            },
        )
        .unwrap();
        let t = Instant::now();
        let e = s.eval("while (true) {}").unwrap_err();
        assert!(matches!(e, ScriptError::TooSlow), "{e}");
        assert!(t.elapsed() < Duration::from_secs(2), "stopped in time");
        // The next call works.
        s.eval("engine.setValue('a', 'b', 3);").unwrap();
        assert_eq!(h.borrow().values[&("a".into(), "b".into())], 3.0);
    }

    #[test]
    fn memory_hogs_and_errors_fail_the_call_only() {
        let host = Rc::new(RefCell::new(Mock::default()));
        let s = Script::new(
            host,
            Limits {
                memory: 4 * 1024 * 1024,
                ..Default::default()
            },
        )
        .unwrap();
        let e = s
            .eval("var a = []; while (true) { a.push(new Array(100000).fill(1)); }")
            .unwrap_err();
        assert!(
            matches!(e, ScriptError::Js(_) | ScriptError::TooSlow),
            "{e}"
        );
        let e = s.eval("throw new Error('kaputt');").unwrap_err();
        assert!(e.to_string().contains("kaputt"), "{e}");
        s.eval("var ok = 1;").unwrap();
    }

    #[test]
    fn missing_mixxx_functions_fail_clearly_and_are_listed() {
        let (s, _) = make();
        let e = s.eval("engine.noSuchThing(1);").unwrap_err();
        assert!(
            e.to_string()
                .contains("engine.noSuchThing wird nicht unterstützt"),
            "{e}"
        );
        assert_eq!(s.unsupported(), vec!["engine.noSuchThing".to_string()]);
    }

    #[test]
    fn connections_call_back_on_change_at_most_sixty_times_a_second() {
        let (s, h) = make();
        s.eval(
            "var seen = []; \
             var c = engine.makeConnection('[Channel1]', 'play', function (v, g, k) { seen.push(v); engine.setValue('t', 'n', seen.length); }); \
             engine.connectControl('[Channel1]', 'volume', function (v) { engine.setValue('t', 'vol', v); });",
        )
        .unwrap();
        assert_eq!(s.connections(), 2);
        let t0 = Instant::now();
        // Nothing changed since connecting: no callback.
        s.poll(t0).unwrap();
        assert!(!h.borrow().values.contains_key(&("t".into(), "n".into())));
        h.borrow_mut().set_value("[Channel1]", "play", 1.0);
        s.poll(t0 + Duration::from_millis(1)).unwrap();
        assert_eq!(h.borrow().values[&("t".into(), "n".into())], 1.0);
        // Changes within 16 ms wait for the next look.
        h.borrow_mut().set_value("[Channel1]", "play", 0.0);
        s.poll(t0 + Duration::from_millis(5)).unwrap();
        assert_eq!(h.borrow().values[&("t".into(), "n".into())], 1.0);
        s.poll(t0 + Duration::from_millis(30)).unwrap();
        assert_eq!(h.borrow().values[&("t".into(), "n".into())], 2.0);
        // trigger() calls the callback with the current value; disconnect stops it.
        h.borrow_mut().set_value("[Channel1]", "volume", 0.7);
        s.eval("engine.trigger('[Channel1]', 'volume');").unwrap();
        assert_eq!(h.borrow().values[&("t".into(), "vol".into())], 0.7);
        s.eval("c.disconnect(); engine.connectControl('[Channel1]', 'volume', null, true);")
            .unwrap();
        assert_eq!(s.connections(), 0);
    }

    #[test]
    fn nothing_reaches_the_file_system_or_network() {
        let (s, _) = make();
        s.eval(
            "if (typeof require !== 'undefined' || typeof std !== 'undefined' || typeof os !== 'undefined' \
                 || typeof fetch !== 'undefined' || typeof process !== 'undefined') throw new Error('leak');",
        )
        .unwrap();
    }
}
