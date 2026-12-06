# Sync: MIDI Clock and Ableton Link

CrateDeck can share the tempo and the bars of its sync master with other programs and devices.

| | Status |
|---|---|
| **MIDI Clock out** to drum machines and synthesizers | built in (Settings → Sync) |
| **Ableton Link** | **not built in yet** – the logic is prepared and tested, the library is missing (see below) |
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
* **Timing:** a thread with raised priority plans the next messages (8 ms ahead), sleeps until about 3 ms before each
  one and waits actively for the rest. Measured on the development machine (Windows 11, release build,
  10 s at 120 BPM, `cargo test --release midi_clock_jitter -- --ignored --nocapture`): mean lateness 0.001 ms,
  worst 0.09 ms between planned time and the moment `send` is called. What the MIDI driver and cable add after that
  is not part of this number.

Pure logic with tests (`crates/core-audio/src/clock.rs`): ticks in a time window (120 BPM = 20.833 ms apart), Start
on the bar, Song Position Pointer, Stop/Start, tempo ramp and tempo marker without phase error, latency shift, never
backwards in time.

## Ableton Link (prepared, not built in)

Ableton Link is a C++ library under **GPL-2.0-or-later** (alternatively a proprietary licence); CrateDeck is
GPL-3.0-or-later, so using it is possible. It must only be linked into the app crate, never into the MIT/Apache
crates under `crates/`.

**Why it is not in yet:** the Rust binding `rusty_link` (0.4.9, GPL-2.0-or-later) builds the official C extension
with **CMake and a C++17 compiler** and generates its bindings with **bindgen (libclang)**. Neither CMake nor libclang
were available on the development machine, so the build could not be tried on Windows, and not on macOS or Linux
either. Code that cannot be built is not shipped. To add it:

1. add `rusty_link` as an optional dependency of the app crate (feature `link`), allow GPL-2.0-or-later for exactly
   these crates in `deny.toml` with a reason, add it to `THIRD_PARTY.md`;
2. install CMake and LLVM in the CI images of all three systems;
3. write the adapter: one Link object for the program; per audio buffer the adapter hands only numbers in (beat at the
   start of the buffer, tempo, phase, peers, playing) through a preallocated state, using the audio variant of the
   session state; it writes the tempo of the leader back;
4. go through `TEST-PLAN.md` of the Link repository and record the results in `docs/QA.md`.

**Prepared and tested** (`core_audio::clock`): conversion of a deck position to a beat of the shared timeline,
phase inside a quantum and the shortest phase error, the **role** (CrateDeck leads only if a master plays and – when
peers are in the session – the user did something; joining never takes over a running session), and smoothing of
the tempo so followers run after it without jumps.

Notes for the interface when it comes: the name is "Ableton Link"; no logo without checking Ableton's guidelines
(the PDF is in the Link repository).

## Limits

* MIDI Clock out only; no clock in.
* The clock needs a master with a tempo (a track with a beat grid). Without one nothing is sent.
* The Song Position Pointer is the bar's position on the master's own timeline, not a song position of the device.
