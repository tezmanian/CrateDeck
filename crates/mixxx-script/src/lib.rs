//! # mixxx-script
//!
//! Runs the JavaScript of Mixxx controller mappings in an embedded QuickJS
//! engine, behind the small part of Mixxx's script interface that mappings
//! use (`engine.*`, `midi.*`). This is the foundation of the script layer:
//!
//! * **no file system, network or processes** – QuickJS comes without the
//!   `std`/`os` modules and nothing of the kind is added,
//! * **time limit per call** (default 20 ms) and a **memory limit**: a script
//!   that hangs or runs wild is stopped and the call fails; the host program
//!   goes on,
//! * a function that is not rebuilt throws a clear error ("Mixxx-Funktion
//!   engine.X wird nicht unterstützt") and is listed in
//!   [`Script::unsupported`],
//! * timers (`engine.beginTimer`) run on the thread that calls
//!   [`Script::tick`].
//!
//! Everything runs on the thread that owns the [`Script`]. It is never
//! meant for the audio callback.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Function, Persistent, Runtime, Value};

/// What a script can reach of the program.
pub trait Host {
    /// `engine.getValue(group, key)`.
    fn get_value(&mut self, group: &str, key: &str) -> f64;
    /// `engine.setValue(group, key, value)`.
    fn set_value(&mut self, group: &str, key: &str, value: f64);
    /// `midi.sendShortMsg(status, data1, data2)`.
    fn send_short(&mut self, status: u8, d1: u8, d2: u8);
    /// `midi.sendSysexMsg(bytes, length)`.
    fn send_sysex(&mut self, bytes: &[u8]);
    /// `engine.log` / `print`.
    fn log(&mut self, text: &str);
}

/// Limits of one script.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Longest time one call may take.
    pub call_time: Duration,
    /// Memory the engine may use (bytes).
    pub memory: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            call_time: Duration::from_millis(20),
            memory: 32 * 1024 * 1024,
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

#[derive(Default)]
struct Shared {
    timers: Vec<Timer>,
    next_timer: u32,
    unsupported: Vec<String>,
}

/// A script engine for one mapping.
pub struct Script {
    // Field order: the context goes before the runtime.
    ctx: Context,
    _rt: Runtime,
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

impl Script {
    /// A new engine with the Mixxx interface connected to `host`.
    pub fn new(host: Rc<RefCell<dyn Host>>, limits: Limits) -> Result<Self, ScriptError> {
        let rt = Runtime::new().map_err(|e| ScriptError::Js(e.to_string()))?;
        rt.set_memory_limit(limits.memory);
        rt.set_max_stack_size(512 * 1024);
        let deadline = Rc::new(RefCell::new(Instant::now() + limits.call_time));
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
            let engine = rquickjs::Object::new(ctx.clone())?;
            let hh = h.clone();
            engine.set(
                "getValue",
                Function::new(ctx.clone(), move |g: String, k: String| -> f64 {
                    hh.borrow_mut().get_value(&g, &k)
                })?,
            )?;
            let hh = h.clone();
            engine.set(
                "setValue",
                Function::new(ctx.clone(), move |g: String, k: String, v: f64| {
                    hh.borrow_mut().set_value(&g, &k, v)
                })?,
            )?;
            let hh = h.clone();
            let log = Function::new(ctx.clone(), move |t: String| hh.borrow_mut().log(&t))?;
            engine.set("log", log.clone())?;
            g.set("print", log)?;
            let hh = h.clone();
            let midi = rquickjs::Object::new(ctx.clone())?;
            midi.set(
                "sendShortMsg",
                Function::new(ctx.clone(), move |s: u8, a: u8, b: u8| {
                    hh.borrow_mut().send_short(s, a, b)
                })?,
            )?;
            let hh = h.clone();
            midi.set(
                "sendSysexMsg",
                Function::new(ctx.clone(), move |data: Vec<u8>, _len: rquickjs::function::Opt<u32>| {
                    hh.borrow_mut().send_sysex(&data)
                })?,
            )?;
            // Timers: the callback is a function or a string of code.
            let s1 = sh.clone();
            engine.set(
                "beginTimer",
                Function::new(
                    ctx.clone(),
                    move |ms: f64, cb: Value<'_>, once: rquickjs::function::Opt<bool>| -> rquickjs::Result<u32> {
                        let ctx = cb.ctx().clone();
                        let f = match cb.as_function() {
                            Some(f) => f.clone(),
                            None => {
                                let code: String = cb.get()?;
                                ctx.eval::<Function, _>(format!("(function(){{ {code} }})"))?
                            }
                        };
                        let mut s = s1.borrow_mut();
                        s.next_timer += 1;
                        let id = s.next_timer;
                        let every = Duration::from_millis(ms.max(1.0) as u64);
                        s.timers.push(Timer {
                            id,
                            every,
                            next: Instant::now() + every,
                            once: once.0.unwrap_or(false),
                            callback: Persistent::save(&ctx, f),
                        });
                        Ok(id)
                    },
                )?,
            )?;
            let s2 = sh.clone();
            engine.set(
                "stopTimer",
                Function::new(ctx.clone(), move |id: u32| {
                    s2.borrow_mut().timers.retain(|t| t.id != id);
                })?,
            )?;
            // Anything else of `engine` fails loudly and is listed.
            let s3 = sh.clone();
            g.set("__missing", Function::new(ctx.clone(), move |name: String| {
                let mut s = s3.borrow_mut();
                if !s.unsupported.contains(&name) {
                    s.unsupported.push(name);
                }
            })?)?;
            g.set("engine", engine)?;
            g.set("midi", midi)?;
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
            shared,
            deadline,
            limits,
        })
    }

    fn guarded<T>(
        &self,
        f: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<T>,
    ) -> Result<T, ScriptError> {
        *self.deadline.borrow_mut() = Instant::now() + self.limits.call_time;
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

    /// Run script source (a mapping's file).
    pub fn eval(&self, source: &str) -> Result<(), ScriptError> {
        self.guarded(|ctx| ctx.eval::<(), _>(source))
    }

    /// Call a global function with numbers (`init`, `Prefix.handler`, …).
    pub fn call(&self, path: &str, args: &[f64]) -> Result<(), ScriptError> {
        let args = args.to_vec();
        let path = path.to_string();
        self.guarded(move |ctx| {
            let mut cur: Value = ctx.globals().into_value();
            let mut this: Value = cur.clone();
            for part in path.split('.') {
                this = cur.clone();
                let o = cur
                    .as_object()
                    .ok_or_else(|| rquickjs::Error::new_from_js("value", "object"))?
                    .clone();
                cur = o.get(part)?;
            }
            let f = cur
                .as_function()
                .ok_or_else(|| rquickjs::Error::new_from_js("value", "function"))?
                .clone();
            let mut a = rquickjs::function::Args::new(ctx.clone(), args.len());
            a.this(this)?;
            for v in args {
                a.push_arg(v)?;
            }
            f.call_arg::<()>(a)
        })
    }

    /// Fire the timers that are due at `now` (call regularly, about every
    /// millisecond). A failing timer is stopped and its error returned.
    pub fn tick(&self, now: Instant) -> Result<(), ScriptError> {
        let due: Vec<(u32, Persistent<Function<'static>>, bool)> = {
            let mut s = self.shared.borrow_mut();
            let mut v = Vec::new();
            for t in s.timers.iter_mut().filter(|t| t.next <= now) {
                t.next = now + t.every;
                v.push((t.id, t.callback.clone(), t.once));
            }
            s.timers.retain(|t| !(t.next > now && due_once(&v, t.id)));
            v
        };
        let mut first_err = None;
        for (id, cb, _) in due {
            let r = self.guarded(|ctx| cb.restore(&ctx)?.call::<_, ()>(()));
            if let Err(e) = r {
                self.shared.borrow_mut().timers.retain(|t| t.id != id);
                first_err.get_or_insert(e);
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Number of running timers.
    pub fn timers(&self) -> usize {
        self.shared.borrow().timers.len()
    }

    /// `engine.*` functions the scripts asked for that are not rebuilt.
    pub fn unsupported(&self) -> Vec<String> {
        self.shared.borrow().unsupported.clone()
    }
}

fn due_once(v: &[(u32, Persistent<Function<'static>>, bool)], id: u32) -> bool {
    v.iter().any(|(i, _, once)| *i == id && *once)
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
        let (s, h) = make();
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
        let e = s
            .eval("engine.scratchEnable(1, 2, 3, 4, 5, 6);")
            .unwrap_err();
        assert!(
            e.to_string()
                .contains("engine.scratchEnable wird nicht unterstützt"),
            "{e}"
        );
        assert_eq!(s.unsupported(), vec!["engine.scratchEnable".to_string()]);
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
