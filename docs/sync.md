# Sync: MIDI Clock and Ableton Link

CrateDeck can share the tempo and the bars of its sync master with other programs and devices.

| | Status |
|---|---|
| **MIDI Clock out** to drum machines and synthesizers | built in (Settings → Sync) |
| **Ableton Link** | built in (Settings → Sync, **LINK** in the top bar) |
| MIDI Clock in (CrateDeck follows a device) | later |

## The master clock

Once per audio callback the engine writes where the **sync master** is – its beat at the start of the buffer
(0 = first downbeat), its effective tempo (tempo of the grid at that place × playback speed) and the time of the
callback – into a block of atomics (`Shared::clock`). No lock, no allocation, no network and no MIDI in the callback.
Everything else reads that block on its own thread.

The source is the sync leader; without SYNC the deck chosen as master, else the deck that plays and was started
first. The clock always belongs to the **real master**: in the sandbox it keeps following what the audience hears.

## MIDI Clock out

Settings → Sync → MIDI Clock, and the **CLK** button in the top bar (shows the tempo, click = on/off).

* **Outputs:** any MIDI output, also those of a controller; several at once. Output ports are opened by the clock
  thread; if the port is already used exclusively by another program (some Windows drivers), it cannot be opened and
  the settings say so.
* **24 pulses per quarter note**: `F8`. **Start** `FA` on the **next bar** of the master when it starts to play
  (the clock ticks run before, so the device already knows the tempo); **Stop** `FC` when the master stops or
  the clock is switched off. Optional **Song Position Pointer** `F2` (position of that bar in sixteenth notes)
  before Start.
* **Tempo changes** (pitch fader, tempo markers in the track, ramps): the distance of the ticks follows at once, the
  phase does not jump – the next tick is the next multiple of 1/24 beat on the new tempo line; a ramp is followed by a
  curve, not a line per buffer.
* **Latency compensation** in ms, also negative. The latency of the audio device is already added, so the clock falls
  together with what is heard; many devices need a head start (negative).
* **Timing:** the thread (`src/rt_timing.rs`) asks the system for steady wake-ups: **Windows** `timeBeginPeriod(1)` (without it `sleep` rounds
  up to the 15.6 ms timer tick), **macOS** a real-time policy (`thread_time_constraint_policy`: period 1 ms,
  computation 0.1 ms, constraint 0.5 ms) and an activity "user initiated + latency critical" so App Nap and timer
  coalescing do not delay it, **Linux** the highest priority the user may have (a warning in the log, no error, when
  the right is missing). It plans the next messages (8 ms ahead), sleeps until about 3 ms before each one and waits
  actively for the rest. The Link thread does the same.

  Measured (10 s at 120 BPM, release build, `cargo test --release midi_clock_jitter -- --ignored --nocapture`, between
  planned time and the moment `send` is called; what the MIDI driver and cable add after that is not part of it):

  | System | Mean | 99 % under | Worst | When |
  |---|---|---|---|---|
  | Windows 11 (development machine, desktop in use) | 0.002–0.018 ms | 0.022 ms | 0.6–1.8 ms (single messages) | 2026-12-06 |
  | macOS | – not measured yet | | | by hand, see `docs/QA.md` 11d |
  | Linux | – not measured yet | | | by hand, see `docs/QA.md` 11d |

  The worst single message depends on what else the machine does at that moment; the test asserts the mean (< 0.5 ms)
  and the 99 % value (< 2 ms) only in this by-hand run. The normal tests check no wall-clock limits (CI machines
  vary): they check that all messages go out, in order, never early, with the right spacing of the plan.

Pure logic with tests (`crates/core-audio/src/clock.rs`): ticks in a time window (120 BPM = 20.833 ms apart), Start
on the bar, Song Position Pointer, Stop/Start, tempo ramp and tempo marker without phase error, latency shift, never
backwards in time.

## Ableton Link

Settings → Sync → Ableton Link and the **LINK · n** button in the top bar (n = other participants). Options: Link on/off,
**quantum** (beats per bar, default 4), **share start/stop**, **Link as master**.

**How it is built.** Link is a C++ library (GPL-2.0-or-later; CrateDeck is GPL-3.0-or-later). It is a git submodule
in `third_party/link` (tag `Link-3.1.5`, with ASIO standalone, Boost Software License, as its own submodule:
`git submodule update --init --recursive`; the CI checks out submodules recursively). `build.rs` compiles the official
C extension `abl_link` (one C++ file) with the `cc` crate and the C++ compiler Rust needs anyway (MSVC Build Tools,
Xcode/clang, gcc/clang) – **no CMake, no libclang**. The platform settings are those of Link's own
`cmake_include/ConfigureAbletonLink.cmake`. The ~25 functions CrateDeck uses are declared by hand in `src/link/ffi.rs`
after `abl_link.h`; a test checks the struct sizes and creates Link, reads tempo and clock, changes the tempo and
destroys it. Without the submodule the app builds **without** Link with a warning in the build log, and the settings
say "not part of this build". Only the app crate builds and links Link; `crates/` stay free of GPL code.
Linking the GPL-2.0-or-later library into the GPL-3.0-or-later app is allowed (GPL-2.0-or-later includes version 3).

**Two roles, shown in the settings:**

1. **CrateDeck sets the tempo** – a master deck plays *without* SYNC (the DJ's own tempo), or nobody else is in the
   session. The session gets the tempo and the phase of that deck (`set_tempo`; phase with `force_beat_at_time` when
   alone, otherwise `request_beat_at_time` so peers are not thrown off).
2. **CrateDeck follows Link** – a deck with SYNC plays while others are in the session, or "Link as master" is on, or
   no deck plays. The pitch fader of the master deck is moved so that its tempo and its phase follow the session (a
   phase-locked loop, about half a second to pull in, steps limited so there are no jumps); the decks synced to it follow
   the deck as always. If the pitch range of the deck cannot reach the session tempo, the settings say so.

**Joining never takes over a running session.** A deck with SYNC adopts the session's tempo; only a deck without SYNC
(or a changed state of the master the user caused) leads.

**Where it runs.** On its own thread (`cratedeck-link`, raised priority, timer resolution and App-Nap protection like the MIDI Clock thread: `src/rt_timing.rs`), about every 5 ms, never in the audio callback.
It reads the snapshot the callback writes (beat, tempo, time, deck) and converts the time of the buffer to Link's clock,
adding the **latency of the audio device and the latency compensation** of the Sync tab. The sandbox does not matter:
the snapshot is the real master. (The audio-thread variant of the session state exists in the wrapper, but is not used:
the app-thread variant is enough for a loop of 5 ms and keeps Link out of the callback completely.)

**Start/stop sharing.** Local play on the master deck starts the session, stop stops it. A start from the session starts
the **first loaded deck** on the next bar of the session (timed by the adapter thread, about a millisecond accurate, not
sample-accurate); a stop from the session pauses the master deck.

**Measured** (this machine, Windows 11, two Link participants in one process over the network,
`cargo test --release link::sync -- --ignored --nocapture --test-threads=1`): another Link app adopts a tempo set by one
participant with a beat difference of 0.0009 ms; a pretend master deck without SYNC makes the other app see 120.0000 BPM
with 0.002 ms phase difference; a deck with SYNC joining a session of 126 BPM moves its pitch fader to 0.625 (= 126 BPM
on a 120 BPM track at ±8 %) and settles to 0.001 ms phase difference. These are differences between Link clocks on one
machine, not measurements of the sound; see the audio test in `docs/QA.md`.

**Names.** "Ableton Link" is a name of Ableton AG. It is used to say that CrateDeck can sync with it; there is no logo.
The Link guidelines (PDF in `third_party/link`) apply.

Pure logic with tests: `core_audio::clock` (shared timeline, phase, roles, tempo smoothing) and `src/link/control.rs`
(phase-locked loop, pitch fader position, convergence).

## Limits

* MIDI Clock out only; no clock in.
* The clock needs a master with a tempo (a track with a beat grid). Without one nothing is sent.
* The Song Position Pointer is the bar's position on the master's own timeline, not a song position of the device.
* Link: no tempo control without a master deck (the tempo is the tempo of the deck); a deck follows with its pitch
  range, not by switching to a multiple of the session tempo (a session tempo outside the range is reported);
  starting from the session starts the first loaded deck.
