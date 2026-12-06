<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/cratedeck-logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/branding/cratedeck-logo-light.svg">
    <img alt="CrateDeck" src="assets/branding/cratedeck-logo-dark.svg" height="72">
  </picture>
</p>

<p align="center"><b>English</b> · <a href="README.de.md">Deutsch</a></p>

<p align="center">
  <a href="https://github.com/tezmanian/CrateDeck/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/tezmanian/CrateDeck/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
</p>

# CrateDeck

> Formerly “RustDeck”. On first start CrateDeck takes over the settings, the
> library (`library.redb`), the stem cache and the AI models from the old
> `RustDeck` folder (as a copy – the old folder is kept and can be deleted
> afterwards). The log (`cratedeck.log`) records the migration.

Cross-platform DJ software (Windows, macOS, Linux) written in Rust. It has two
or four decks and a mixer with 3-band EQ and filter. Waveforms are GPU-rendered,
and BPM, beatgrid and key are detected automatically.

It also offers:

* sync, hot cues, loops and effects
* stem separation with volume, filter and effects per stem
* key shift and key sync
* a 16-pad sampler with banks and loop recording
* Automix
* headphone cueing, MIDI learn, DVS and recording
* a searchable music library

The interface is available in **German and English**.

![Layout](shots/now.png)

| Four decks | Sampler | Automix |
|---|---|---|
| ![Four decks](shots/four-decks.png) | ![Sampler](shots/sampler.png) | ![Automix](shots/automix.png) |

## Download

Ready-made packages are available under [Releases](https://github.com/tezmanian/CrateDeck/releases)
(checksums in `SHA256SUMS.txt`):

| System | File | Start |
|---|---|---|
| Windows 10/11 (x64) | `CrateDeck-<version>-windows-x64.zip` | unzip, run `cratedeck.exe` |
| macOS (Apple Silicon) | `CrateDeck-<version>-macos-arm64.dmg` | open, drag `CrateDeck.app` to *Applications* |
| macOS (Intel) | `CrateDeck-<version>-macos-x64.dmg` | as above (if included in the release) |
| Linux (x64) | `CrateDeck-<version>-linux-x64.tar.gz` | unpack, run `./cratedeck` or `./install.sh` (menu entry + icons) |

**macOS – first start:** the app is not signed yet. The first time, right-click
`CrateDeck.app` → *Open* and confirm, or after the warning go to *System Settings →
Privacy & Security* → *Open Anyway*.
**Windows:** SmartScreen may warn about an unknown program → *More info* →
*Run anyway*.
**Linux:** needs ALSA (`libasound2`), X11 or Wayland and OpenGL/Vulkan.

Report bugs and contribute: [CONTRIBUTING.md](CONTRIBUTING.md), changes:
[CHANGELOG.md](CHANGELOG.md). After a crash, CrateDeck shows the path of the log file
(`cratedeck-crash.log`) on the next start – please attach it to a bug report.
Manual test run before a release: [docs/QA.md](docs/QA.md).

## Features

| Phase | Content | Status |
|------|--------|--------|
| 1 – MVP | 2 decks, drag & drop from the library, play/pause, CDJ-style cue, click-to-seek in the waveforms, pitch ±8/16/50 % with keylock, mixer (gain, 3-band EQ with kill, channel faders, crossfader with curve, master, peak meters), BPM + beatgrid, SYNC (tempo + phase), scrolling 3-band waveform + overview, library (folder import, table, sorting, instant search), audio device settings | ✅ |
| 2 – Performance | 8 coloured hot cues per deck (saved), auto loop 1/32–32, loop in/out, ½/2×, beat jump, headphone PFL with cue/master mix (separate channel pair or split mode), keys in Camelot with harmonic-mixing colours, playlists, crates, history, Automix (beat-matched transitions with automatic mix points) | ✅ |
| 3 – Effects & controllers | 2 FX units (filter, beat-synced echo, reverb, flanger, phaser, bitcrusher), sweep filter per channel, MIDI learn + saveable mappings (TOML), recording to WAV/FLAC | ✅ |
| 4 – Extensions | Import of Rekordbox XML / Traktor NML (incl. cues, beatgrid, playlists) | ✅ |
| | Timecode vinyl (DVS), relative mode: 1 kHz / 2 kHz / 1.3 kHz carrier, 33/45 rpm, scratching, reverse, needle-lift detection (*Settings → Timecode*, VINYL button per deck) | ✅ |
| | Timecode absolute mode (needle position = track position) for 1 kHz, 2 kHz MK1/MK2 and 1.3 kHz records, Absolute/Relative/Internal per deck, record-end warning, X/Y scope – tested with a signal generator, **not yet with real vinyl** (`docs/live-input.md`) | ✅ |
| | Live input as a deck (turntable, CDJ, synthesizer): channel strip, PFL, rolling waveform, live beat tracker (BPM + phase), can lead the sync; microphone channel with EQ and talkover (`docs/live-input.md`) | ✅ |
| | Four decks (*View → Number of decks*): A/C and B/D switch per side, 4-channel mixer C A B D with crossfader assignment, selectable sync master, MIDI side switching with LED feedback | ✅ |
| | Sampler: 16 slots (2 pages of 8 pads), one-shot/gate/loop, synced loops (Signalsmith), quantized starts, own mixer channel; bank manager with ZIP import/export, sample folders, slot editor, loop recording from master/deck/input | ✅ |
| | Stem channels: volume, filter and effects per stem, acapella/instrumental/drums pads | ✅ |
| | Key Shift (±12 semitones, independent of the tempo) and Key Sync to the other deck; the played key is used everywhere | ✅ |
| | Stem separation (vocals, drums, bass, melody + acapella/instrumental) – DSP method without a model, plus AI (Demucs) via ONNX Runtime, see below | ✅ |
| | Interface languages German / English | ✅ |
| | Manual beatgrid and BPM correction (constant grid): downbeat/beat here, grid ±1/10 ms, BPM ±0.01/0.1 around the play position, ×2/÷2, tap tempo, typed BPM, reset, lock – saved in the library, never overwritten by analysis or import | ✅ |
| | Flexible grids with tempo changes: markers from the analysis (beat following), from rekordbox/Traktor or set by hand; sync, loops, quantize and Automix follow the local tempo | ✅ |
| | Jog wheel and mouse scratching without timecode, slip mode, loop rolls, reverse, censor, brake, spinback | ✅ |
| | One-knob channel effects (filter, dub echo, space, noise, gate/crush, pitch), EQ models (isolator, classic, two bands), Mix Point Link | ✅ |
| | Library: multiple selection, free columns, field search syntax, covers, missing files and disconnected drives, tag editor (optionally into the files), nested playlist folders, folder view and mirrored crates, smart playlists, duplicates, history sessions, M3U8 and rekordbox XML export, suggestions | ✅ |
| | Phrase detection (intro, build-up, drop, break, outro) for Automix mix points and optional hot cues; vocal regions from the vocal stem; headphone preview player in the library | ✅ |
| | Signed packages (macOS notarisation, Windows code signing) | open |

## Building

Requirement: **Rust stable ≥ 1.89** (`rustup`, <https://rustup.rs>).

```sh
cargo build --release        # build the program
cargo run --release          # start it
cargo test --workspace       # all unit tests (DSP, analysis, library, MIDI, translations …)
cargo clippy --workspace --all-targets   # no warnings
cargo fmt --all
```

`cratedeck --screenshot image.png` starts with demo content, renders ~120 frames,
saves a screenshot and exits. `CRATEDECK_LANG=en` (or `de`) forces the interface
language, e.g. for screenshots.

### Windows

* **Required:** toolchain `stable-x86_64-pc-windows-msvc` with the
  “Visual Studio Build Tools” (C++ workload). ONNX Runtime (AI stems) is
  downloaded automatically as a prebuilt library on the first build and linked statically.
* The GNU toolchain is no longer sufficient for the AI stems (there is no prebuilt
  ONNX Runtime for it).
* Audio driver: **WASAPI** is always included.
* **ASIO** (lowest latency with pro audio interfaces):
  1. download and unpack the ASIO SDK from Steinberg,
  2. set the environment variable `CPAL_ASIO_DIR` to the SDK folder,
  3. install LLVM/Clang (for `bindgen`, set `LIBCLANG_PATH`),
  4. `cargo build --release --features asio`.
  “ASIO” then appears under *Settings → Audio → Driver*.
* Icon, product name and description are embedded into `cratedeck.exe` by
  `build.rs` (crate `winresource`).

### macOS

```sh
xcode-select --install       # Command Line Tools
cargo build --release
```

Audio via **CoreAudio**. macOS may ask for permission on the first MIDI access.
App bundle `CrateDeck.app` (icon `cratedeck.icns`, bundle ID
`org.cratedeck.CrateDeck`): `packaging/macos/make-app.sh` or `cargo bundle --release`.

### Linux

Required packages (Debian/Ubuntu):

```sh
sudo apt install build-essential pkg-config libasound2-dev libudev-dev \
    libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
    libgl1-mesa-dev libvulkan1 libdbus-1-dev
cargo build --release
```

Fedora: `alsa-lib-devel systemd-devel libxkbcommon-devel wayland-devel libX11-devel`.
Audio via **ALSA** (PipeWire/PulseAudio through their ALSA plugin). **JACK**:
install `libjack-jackd2-dev` and run `cargo build --release --features jack`.

Installation with a menu entry and icons (`share/applications/cratedeck.desktop`,
`share/icons/hicolor/<size>/apps/cratedeck.png`): `packaging/linux/install.sh [PREFIX]`
(default `~/.local`).

## Usage (short version)

* **Language:** German or English under *View → Language* or at the top of the
  *Settings*; “System language” follows the operating system (default).
* **Loading music:** *File → Import folder* or drop folders/files into the window.
  New files in imported folders are picked up automatically.
  No music of your own yet: *File → Create demo tracks*.
* **Track onto a deck:** drag it from the table onto a deck or waveform,
  double-click (free deck) or use the right-click menu.
* **CUE (CDJ behaviour):** paused → sets the cue point; held on the cue point
  → preview, releasing jumps back; during playback → back to the cue and stop;
  hold CUE + PLAY → keeps playing.
* **Hot cues:** an empty pad sets, a set pad jumps; right-click/Shift deletes.
* **SYNC:** matches tempo and beat phase to the playing deck (stays locked).
* **Correcting the beatgrid:** pad mode **GRID** on the deck. *DOWNBEAT* makes the
  play position beat 1 of the bar, *BEAT* only moves the nearest beat there,
  *−1 ms / +1 ms* shifts the grid (Shift: 10 ms), *BPM −/+* changes the tempo by
  0.01 (Shift: 0.1) while the beat under the play position stays put, *÷2 / ×2* fixes
  half/double detections. Below: *TAP* (from 4 taps, starts over after a 2 s pause),
  *RESET* (back to the analysis) and *LOCK*. In GRID mode the large waveform shows bar
  lines numbered 1–4 and can be dragged with the mouse to move the grid (Shift = fine).
  In GRID mode, clicking the BPM in the deck header opens the input. Every correction is saved
  immediately and locks the grid (padlock next to the BPM and in the library;
  right-click → *Lock/unlock grid*). For locked, manual or Rekordbox/Traktor grids
  the analysis only updates key and loudness. With SYNC running, the follower
  re-aligns its phase once after the change. Keyboard/MIDI: actions “Grid: …” and
  “Tap tempo” (defaults `Alt+T`/`Alt+Y` tap, `Alt+Q`/`Alt+I` downbeat here); MCP: `set_beatgrid`.
* **Tempo changes (variable grid):** tracks with played drums or tempo changes
  get several grid markers. The analysis finds them itself, and imports from
  rekordbox/Traktor bring theirs. In GRID mode the markers appear as flags with
  their tempo; *MARKER* sets, removes and jumps between them or simplifies the
  grid. All grid edits act on the section at the play position. In the
  library “~” before the BPM marks a variable tempo.

  ![Variable grid](shots/vargrid.png)
* **Beatgrid and beatmatching:** the *GRID* button on each waveform shows or
  hides the beatgrid in all waveforms (any pad mode; GRID mode always shows it).
  The waveforms are drawn in real time: decks at the same tempo have equally wide
  beats, so synced grids line up. Next to the BPM is the difference to the sync
  master (e.g. “+0.12”). Under the overview a phase bar shows whether the beat is
  ahead (right) or behind (left). Double-click the BPM to type a target BPM; if it
  is outside the pitch range, CrateDeck offers to switch to ±16 % / ±50 %. ◀◀ / ▶▶
  under the pitch fader bend the tempo while held. Shift-drag moves the pitch
  fader finely, and MIDI pitch-bend messages give 14-bit resolution.
* **Keyboard:** all main functions, freely assignable under *Settings → Keyboard*.
  Defaults: deck A `Q` cue, `W` play, `E` sync, `1–8` hot cues; deck B `I` cue,
  `O` play, `P` sync, `Shift+1–8`; `Shift+←/→` loads the selected track,
  `Ctrl+F` search, `Ctrl+R` record.
* **MIDI:** *Settings → MIDI*: choose a controller, click “Learn” next to a
  function and move the control. Mappings are saved as TOML
  (`<config>/CrateDeck/midi/mapping.toml`) and can be exported/loaded.

### Library

![Library with columns, playlist folders, smart playlist and suggestions](shots/library.png)

*Field search, a multiple selection, extra columns (colour, rating, year,
format), playlist folders with a smart playlist and the suggestions panel.*

* **Selection:** click, Shift-click (range), Ctrl/Cmd-click (add), Ctrl/Cmd+A.
  Every action in the right-click menu works on the whole selection –
  dragging into a list, analysing, stems, Automix, tag editing, removing
  (with confirmation).
* **Columns:** right-click on the table header shows or hides columns
  (album, year, comment, rating stars – clickable, plays, last played, added,
  format/bitrate, LUFS, colour, cover, …). Drag a header to reorder it; widths
  and order are saved.
* **Search syntax:** plain words search everywhere; fields narrow it down:
  `bpm:120-128`, `bpm:>=124`, `key:8A` (`key:8A~` = harmonically compatible),
  `genre:house`, `rating:>=4`, `year:2020-2024`, `added:<30d`,
  `lastplayed:>90d`, `stems:ki`, `missing:yes`, `offline:yes`, `-artist:xyz`
  excludes, `"deep house"` keeps spaces. The **?** next to the search field
  lists everything; a ⚠ shows unknown fields.
* **Covers** are read in the background into a cache and shown in the deck
  header and as a column.
* **Missing files** are greyed with ⚠; the filter *Missing files (n)* shows
  them. Right-click → *Locate file …* or *Search folder …* finds moved files
  by name, length and size and keeps cues, lists and history.
* **Tags:** right-click → *Edit tags …* for one or many tracks (only changed
  fields are written). *Write tags into files* (off by default) also changes
  the audio files – safely through a verified copy, never for a track that is
  loaded on a deck.
* **Playlist folders:** *+* next to *Playlists & crates* creates playlists,
  crates, smart playlists and folders; folders nest, lists and folders are
  moved by dragging, deleting a folder moves its content up. rekordbox and
  Traktor imports keep their folders.
* **Folder view:** *Folders* in the sidebar shows the music folders as on disk
  (*incl. sub folders* switch) and follows changes on disk. When importing a
  folder CrateDeck asks: collection only, collection and folder view
  (default), or also mirrored as crates. Mirrored crates (↻) stay connected:
  new files are added, nothing is removed automatically; *Disconnect from the
  folder* turns them into normal crates.
* **Smart playlists (⚡):** rules in the search syntax, “all rules” or “any
  rule”, sort and limit; they update by themselves.
* **Duplicates:** *File → Find duplicates …* groups tracks with the same
  normalised title and artist and a length within ±2 s (optionally loudness
  as a light fingerprint). Choose the track to keep; list entries, cues,
  rating and plays move to it.
* **History in sessions:** a new session starts after a 2-hour pause or by
  right-click on *History → Start a new session*. A session can be saved as
  a playlist or exported/copied as a text track list.
* **Export:** *File → Export as rekordbox XML …* (tracks, cues, grid,
  playlists and folders) and M3U8 for the view or any list.
* **External drives:** CrateDeck remembers the drive of every music folder
  (volume serial / UUID). Tracks on an unplugged drive are *not connected*
  (⏏, greyed), not missing; *Connected drives only* hides them. When the drive
  comes back, CrateDeck watches it again, syncs its folders (“12 new tracks”)
  and resumes paused analysis and stem jobs. A new drive letter or mount
  point is detected and all paths (tracks, crates, sample folders, sampler
  banks) are rewritten.
* **Suggestions:** the *Suggestions* button shows tracks that mix well after
  the playing deck (played key and tempo) – double-click loads onto the free
  deck.
* **Preview:** Space or the ▶ in a row plays the track on the **headphones
  only** (never on the master, no sync, no effects), from the first hot cue or
  about 30 % in. The strip above the table shows a small overview with phrases
  and vocals – click to jump. Tracks on a disconnected drive only give a
  notice.
* **Phrases:** the analysis splits tracks on the beatgrid into intro,
  build-up, drop/main part, break and outro (energy per 8 bars). The deck
  overview shows them as coloured bands; Automix uses the end of the intro
  and the start of the outro as mix points unless set by hand. *Settings →
  Library → Hot cues on phrase borders* fills empty slots only.
* **Vocals:** with stems computed, CrateDeck finds where the vocal stem
  sings and marks it along the top of the deck overview. Search
  `vocals:intro` (intro without vocals), `vocals:none` (instrumental) or
  `vocals:yes`; tracks without stems never match.

### HID controllers

* Controllers that speak **HID** instead of MIDI (Native Instruments Traktor Kontrol S2/S3/S4, Z1, F1, MX2,
  EKS Otus, Pioneer CDJs in HID mode, …) run the **Mixxx HID mappings** through the Mixxx script layer – recognised by
  vendor/product/usage/interface, searched every 2 s, unplug/replug without a restart, one thread per device
  (*Settings → MIDI → HID controllers*). Linux needs the udev rules (`packaging/linux/70-cratedeck-hid.rules`, in
  the tarball and AppImage); macOS may ask for "Input Monitoring". The trial run over the 18 Mixxx HID mappings
  passes for 16 (two Mixxx scripts fail on their own). Screens of the devices are not supported. **Only tested with
  synthetic reports – no real device.** All HID mappings are "community, untested". See `docs/hid.md`.

### Sync: MIDI Clock

* **MIDI Clock out** (*Settings → Sync*, **CLK** in the top bar): tempo and bars of the sync master to drum
  machines and synthesizers on any MIDI outputs – 24 pulses per quarter note, Start on the next bar, Stop,
  optional Song Position Pointer, latency compensation. The clock follows the real master, also in the sandbox.
  **Ableton Link** (button **LINK · n**) shares tempo and phase in both directions: a deck without SYNC sets the
  tempo of the session, a deck with SYNC follows it; joining never takes over a running session. Link is compiled
  from the `third_party/link` submodule with the C++ compiler Rust already needs (no CMake, no libclang).
  "Ableton Link" is a name of Ableton AG. Details: [docs/sync.md](docs/sync.md).

### Streaming: network speakers (Sonos, DLNA) and going live

![Settings → Streaming](shots/streaming.png)

* **Settings → Streaming** has everything about streaming in one tab: the **network speakers**, **Go live** (Icecast /
  Shoutcast) and the **local stream server**, plus a network monitor.
* **Network speakers:** CrateDeck plays the master on **Sonos** (also groups, rooms with their own volume, title in
  the Sonos app) and other **DLNA/UPnP-AV** renderers by serving the master as an HTTP stream and telling the speaker
  over UPnP to play it. Made for Automix and parties: several seconds of delay, the headphones stay undelayed and the
  top bar shows the delay. Windows asks once for the firewall (the speakers fetch the sound from this computer). The
  stream server's address can be copied for any other player. AirPlay was removed (AirPlay 2 is not planned).
  **Tested against a pretend Sonos only – no real speaker was available.** Details:
  [docs/network-speakers.md](docs/network-speakers.md).

### Live broadcast and sandbox

![On air with the sandbox on](shots/broadcast.png)

* **ON AIR** (next to REC) sends the master to Icecast 2 (Ogg Opus or MP3,
  optionally TLS) or Shoutcast v1 (MP3), with the title of the track that is
  really heard, reconnecting after network breaks. Servers are set up in
  *Settings → Streaming*; passwords stay in the system keyring. Details:
  [docs/broadcast.md](docs/broadcast.md).
* **SANDBOX** (button, `Ctrl+B`, MIDI target `sandbox`): the audience keeps
  hearing the mix unchanged while you try things out in the headphones – jump,
  loop, effects, even load another track. CUE/MST blends sandbox and real
  master, a MASTER line shows where the audience is. Leaving it, everything is
  as if nothing had happened; cue and grid changes can be kept or discarded.
  Needs a headphone output; computing costs about double while on. Automix
  keeps running on the real master meanwhile (loads, transitions, titles).

### Controllers

Plug a controller in and CrateDeck looks for a mapping by its port name
(own mappings first, then the bundled ones), loads it, sets its LEDs and
reconnects after unplugging – no restart. Mappings know a Shift layer,
controls that follow the side switch (A/C, B/D), soft takeover, 14-bit
faders, pad modes, coloured LEDs and controls the device handles itself.

| Bundled mapping | Status |
|---|---|
| Hercules DJControl Starlight | works after plugging in, no learning needed: all controls and LEDs from the Hercules support reference, the device's own pad modes shown on screen, base lighting *device / level / off*. Not yet checked on a real device ([reference](docs/controllers/hercules-djcontrol-starlight.md)) |
| Pioneer DDJ-FLX4 | from the official AlphaTheta MIDI list: deck, mixer, jog, pads, LEDs. **Unverified, feedback welcome** ([sources](docs/controllers/herstellerquellen.md)) |

Any other controller works with MIDI learn or an own mapping file;
*Settings → MIDI → Monitor* shows what the device sends. Format, targets,
LED states and how to contribute a mapping: [docs/mappings.md](docs/mappings.md).

### Four decks

![Four decks](shots/four-decks.png)

Switch with *View → Number of decks: 2 / 4* (or in *Settings*). With four decks,
each side shows one deck at a time, with a switch above it: left A/C, right B/D,
like on a four-deck controller.

* **Why a switch:** the full deck with pads and stems stays usable at 1440×900.
* **Same switch for MIDI:** the actions “Left side: toggle A/C” and “Right
  side: toggle B/D” move it, so a two-deck controller can play all four decks.
* **Mixer:** shows C A B D. The L / – / R buttons assign a channel to the
  crossfader (default: A and C left, B and D right).
* **Sync master:** right-click SYNC to choose it. Otherwise it is the playing
  deck that was started first.
* **Back to two decks:** everything looks as before, and C and D are paused.

LEDs for the side switch can be added to a mapping file:

```toml
[[outputs]]
state = "side1.deck3"   # side1.deck1, side1.deck3, side2.deck2, side2.deck4
on = 127
off = 0
[outputs.key]
kind = "Note"
channel = 0
number = 64
```

### Automix

![Automix](shots/automix.png)

Automix plays a list on its own and mixes in time. It is useful for breaks,
background music, warm-up, or when the DJ has to step away.

* **Fill the list:** drag tracks onto *Automix* in the library sidebar,
  right-click a playlist → *Send playlist to Automix*, or right-click a track →
  *Play next*. Drag rows to reorder them.
* **Start:** the AUTOMIX button in the header or *START* in the list. Each
  track starts at its mix-in, on a bar. At the mix-out of the running track
  the next one starts on the bar, synced, and the transition runs beat by beat
  in the audio engine. Afterwards the tempo returns to the new track's original
  tempo.
* **Transition:** EQ swap (default: the old bass goes out and the new bass
  comes in in the middle), crossfade or filter; 8, 16, 32 or 64 beats;
  optional echo-out. Tracks more than ±8 % apart in tempo get a short crossfade
  without sync.
* **Taking over:** touching a fader, EQ, filter, the crossfader or play/cue on
  an Automix deck pauses Automix immediately. *Resume* continues.
* **Mix points:** found by the analysis (silence at the start and end is
  skipped). You can set them yourself with *MIX IN* / *MIX OUT* in the GRID pad
  mode or by right-clicking the waveform.

### Performance: jog, slip, channel FX, EQ models, Mix Point Link

![Performance controls](shots/perform.png)

*Deck A in the FX pad mode with SLIP on and a loop running (the thin SLIP line
in the waveform is where the track would be), the mixer with Dub Echo as channel
effect, and a Mix Point Link from A to B with the countdown in beats.*

* **Scratching without timecode:** map “Jog touch” (note) and “Jog turn”
  (relative control) per deck under *Settings → MIDI*. Touched, the record
  follows the platter, also backwards and on a stopped deck; let go, it spins
  back up to the tempo like a turntable. Turned at the edge, the jog bends the
  pitch. The step coding (two's complement, 64 ± n, sign bit) is chosen per
  binding, steps per turn and seconds per turn per mapping (default: a record
  at 33⅓ rpm, 1.8 s). With the mouse: hold and drag the big waveform of a
  playing deck (switch off under *Settings → MIDI*); paused decks still seek.
  Keylock pauses while scratching.
* **FX pad mode:** *SLIP*, *REVERSE*, *CENSOR* (held), *BRAKE*, *SPINBACK*
  and loop rolls 1/16, 1/8, 1/4; the brake/spinback length (1–4 beats or
  0.5–4 s) is set below the pads. A pad mode keeps the deck height unchanged –
  an extra row would push the stems out of view at 1440×900.
* **Slip:** while SLIP is on, a scratch, a loop, a held hot cue or reverse leave
  the track running on in the background; afterwards the deck continues there
  – in time, also with SYNC and variable grids. Loop rolls (second row of the
  LOOP pad mode: 1/8 … 1, Shift halves) and censor always work like this.
* **Channel FX:** the bar above the crossfader chooses what all channel
  knobs do: *Filter*, *Dub Echo* (¼ / ¾ beat), *Space* (dark / bright
  reverb), *Noise*, *Gate/Crush*, *Pitch* (wobble / vibrato). Centre = off;
  echo and reverb ring out after turning back.
* **EQ models** (*Settings → Audio*): isolator (full kill per band), classic
  DJ-mixer EQ (+6 … −26 dB, shelves and a bell) or two bands. The kill buttons
  are a real kill in every model; switching while playing does not click.
* **Mix Point Link:** *LINK* next to the bar counter of a playing deck (or the
  right-click menu of its waveform) starts the other deck on the bar of this
  track's mix-out, synced and on its own mix-in. Faders and EQ stay with you –
  right-click *LINK* for “transition like Automix”. Both decks show the link
  and the beats until the start; click again to cancel. MCP: `link_mix_points`.

## Stem separation (DSP and AI)

* **Live (DSP):** after loading, each deck separates vocals, drums, bass and melody
  within a few seconds – no model needed, on every platform.
* **AI (Demucs v4 via ONNX Runtime / `ort`):** download a model from Hugging Face under
  *Settings → Components*
  ([smank/htdemucs-onnx](https://huggingface.co/smank/htdemucs-onnx), MIT):
  *HTDemucs* (304 MB) or *HTDemucs FT* (811 MB, best quality). The files are stored in
  the user data folder (`<data>/CrateDeck/Models`), not in the project, and are verified
  with SHA-256.
* **Precompute:** right-click a track/playlist → *Precompute stems*, or the whole
  collection in the settings. Results are stored losslessly (FLAC) in
  `<data>/CrateDeck/Stems` and are used instantly when loading; without saved stems
  the deck separates live (DSP, optionally AI).
* **Stem channels** (below the pads, one per stem V/D/B/M): the letter mutes the
  stem and remembers its volume; the bar sets the volume 0–100 % (drag, mouse wheel
  ±5 %, double-click 100 %) – the coloured fill is the set value, the thin white bar
  the level; the small knob is a filter per stem like the channel filter (left
  low-pass, right high-pass, double-click off). In narrow windows a *VOL / FILTER*
  switch shows one of the two. The pads *ACAPELLA*, *INSTR.* and *DRUMS* restore the
  previous volumes when pressed again. New tracks start with neutral stem controls
  (setting *Reset stem controls when loading*). MIDI learn: volume and filter of every
  stem; keyboard: “Stem … mute/on”; MCP: `set_stems` with `filter`.
* **Key Shift / Key Sync:** pad mode **KEY**: −3 … +3 semitones, *RESET* and *KEY
  SYNC* (smallest shift to the key of the other deck – harmonic or same key, see
  *Settings → Library → Decks*; press again to reset). Click the key chip in the deck
  header for −/+/reset, or use the mouse wheel on it. The chip shows the analysed key
  and the shift (`9A +1`); without keylock the tempo moves the key too, shown as
  `9A → ≈2A` (“≈” = more than 25 cent off). Shifts of ±3 and more are yellow (audible
  artefacts possible). All key hints (library, filters, MCP) use the played key. MIDI
  learn/keyboard: Key −1/+1/Reset/Sync and a −6 … +6 control; MCP: `set_key`.
* **Sampler:** pad mode **SAMPLER** in every deck (pages *1–8* / *9–16*, *STOP*,
  bank menu) or, under *View*, a sampler bar above the library with all 16 slots.
  Load a sample by clicking an empty pad, dragging a library track or an audio file
  onto a pad, or right-click → *Load sample …* / *Take the loop from deck A/B*
  (the active loop becomes a synced loop sample). Right-click a pad for **One-Shot**
  (plays once; pressing again restarts), **Gate** (plays while held) or **Loop**
  (until pressed again), *Sync* (loops are stretched to the master tempo without
  changing the pitch), length in beats (from the file name such as “4 beats” or
  “2 bars”, the tempo analysis or set by hand), volume, name and colour. With QUANT
  on, loops start on the next beat of the master (on the next bar from 4 beats).
  The sampler has its own channel in the effect row (volume, filter, PFL, meter,
  STOP); it does not go through the crossfader, is included in recordings, and the
  FX units can be routed to it with their *S* button. Samples up to 60 s.
  **Banks** (e.g. “Wedding”, “Club”) are saved as `<data>/CrateDeck/samplers/<name>.toml`
  and only *reference* the audio files; a missing file leaves the slot empty with a
  hint. CrateDeck ships no samples – use your own or free sounds with a suitable
  license (e.g. freesound.org with CC0, or the sample packs of your DAW). MIDI/keyboard:
  “Sampler 1–16” (note on = trigger, note off = gate release), stop all, switch page,
  volume and filter; MCP: `sampler_status`, `sampler_trigger`, `sampler_stop`,
  `sampler_load` (library tracks only).
* **Sampler banks, samples, recording:** *Manage banks …* (bank menu or *Settings →
  Sampler*) lists all banks with their used slots: new, rename, duplicate, delete
  (only the bank file, never audio; one bank always remains), export as ZIP with copies
  of the audio files and import (audio goes into the sample folder). Drag a pad onto
  another to swap them, with Ctrl/Cmd to copy; right-click → *Copy to bank …*, *Edit …*
  (start/end on the waveform, fade-in/out, gain and *Normalise*, beats – the file stays
  unchanged) and *Locate file …* for moved files (fixes all banks). The library sidebar
  has **Samples**: all audio files in the sample folders (default
  `<data>/CrateDeck/samples`, more under *Settings → Sampler*, watched for changes)
  with duration, beats/BPM, category and use in banks; ▶ previews on the headphones,
  drag a row onto a pad. **REC** in the sampler pad row records a sample (right-click:
  source master / deck A/B / audio input – not while timecode uses it –, length 1–16
  beats in the master tempo or free, target slot); with QUANT it starts on the next
  beat and ends exactly after the beats. Recordings are saved as FLAC, e.g.
  `Rec 2026-12-04 15-42 126bpm 8beats.flac`, and land on the slot as a synced loop.
* **Effect on single stems:** right-click the A/B button of an FX unit and tick stems,
  e.g. echo on the vocals only (the button then shows `AV`). The effect gets the stem
  before the mix, so an echo rings out after the stem is muted. Without ready stems
  the effect works on the whole deck.
* Test with the real model: `cargo test --release ai_stems -- --ignored --nocapture`.

## MCP server (AI assistants)

CrateDeck contains an MCP server (Model Context Protocol). Enable it under
*Settings → MCP*; it only listens on `127.0.0.1` (default port 7381).

* **Claude Code:** `claude mcp add --transport http cratedeck http://127.0.0.1:7381/mcp`
* **Clients that start a program** (e.g. Claude Desktop):
  `{"mcpServers":{"cratedeck":{"command":"<path>/cratedeck(.exe)","args":["--mcp-stdio"]}}}`
  – `--mcp-stdio` forwards to the running app.

Tools: `get_status`, `search_library`, `list_playlists`, `get_playlist`,
`load_track`, `deck_control` (play/pause/cue/sync/keylock/pfl/eject), `seek`,
`set_tempo`, `hot_cue`, `loop`, `beat_jump`, `set_channel` (fader, gain, EQ,
filter), `set_master` (crossfader, master, headphones), `set_effect`,
`recording`, `suggest_next_tracks` (harmonic + tempo match), `set_beatgrid`
(downbeat_here, nudge_ms, set_bpm, double, halve, reset, lock; `get_status` reports
BPM, downbeat, lock and source of the grid).

The tools run on the GUI thread between two frames; the audio thread is not
touched (commands go through the lock-free queue, as for keyboard/MIDI).

## Architecture

```
app/                     Cargo workspace (root = GUI crate “cratedeck”)
├── src/                 GUI + application logic (eframe/egui, wgpu)
│   ├── i18n.rs          interface languages (tr / tf!), i18n_en.rs = English table
├── crates/core-audio    engine: decks, mixer, EQ, filter, effects, keylock, recorder, cpal
├── crates/analysis      BPM/beatgrid (spectral flux + autocorrelation), key (chroma + Krumhansl), waveforms
├── crates/library       database, import (lofty), search, playlists/crates/history, Rekordbox/Traktor
├── crates/midi          midir, message parser, mappings, MIDI learn
└── vendor/webbrowser    small stand-in crate
```

**Translations:** German is the source language in the code. Plain texts go
through `tr("…")` and are looked up in `src/i18n_en.rs`; texts with values use
`tf!("German {x}", "English {x}")`. A unit test scans the sources and fails for
any `tr` text without an English entry.

**Real-time rules in the audio callback** (`core-audio/src/engine.rs`):
no allocation (all buffers are created at start), no locks (commands through
`rtrb` ring buffers, controls as atomics), no I/O, no logging (dropout/overload
counters are published as atomics and logged by the GUI thread), no freeing of
memory (replaced track buffers go back to the GUI thread through a second ring buffer).

**Deliberate deviations from the suggested stack**

| Suggestion | Implemented | Reason |
|-----------|-----------|-------|
| Decoder thread fills a ring buffer | Loader thread decodes the whole track into RAM (`Arc<TrackBuffer>`) | Instant jumps for hot cues, loops, beat jumps and sync without reload latency; the callback only reads memory. The big DJ programs work this way too. |
| `signalsmith-stretch` | Signalsmith Stretch (MIT) through a small own binding in `crates/stretch` (cc, without bindgen/LLVM), latency compensated by reading ahead; own pitch shifter as a light fallback (setting “High-quality keylock”) | The ready-made crate needs libclang for bindgen; the own binding builds with any C++ compiler. |
| `rusqlite` (SQLite) | `rusqlite` with bundled SQLite (since 0.6; before: `redb`) + in-memory index, background writer | Plain tables that standard tools can read, schema migrations via `user_version`, consistent backups with `VACUUM INTO`. Search and sorting still run in memory (50,000 tracks load in about 0.15 s). Old `redb` libraries are taken over once at start. |
| `aubio` | own analysis | No C dependency, tested with synthetic signals. |

More details are in the doc comments of the modules (`cargo doc --open`).

## Files

* Library: `<data>/CrateDeck/library.sqlite` (SQLite, readable with e.g. DB Browser for
  SQLite – read only while CrateDeck runs), log: `<data>/CrateDeck/cratedeck.log`
  (audio dropouts are logged there as `WARN`)
* Library backups: `<data>/CrateDeck/backups/` – one per day at start, the last 5 are
  kept; restore under *Settings → Library → Restore a backup …* (the current state is
  backed up first)
* Old library: an older `library.redb` is taken over into SQLite once at start (all
  counts are compared); it stays as `library.redb.bak`. Entries that could not be read
  are kept in the table `unreadable`. If the takeover fails, CrateDeck keeps working
  with the old file, shows a notice and tries again at the next start.
* **Full backup:** *File → Back up CrateDeck …* writes a ZIP with the library, settings,
  MIDI mappings and sampler banks (no music, no stems); *File → Restore a backup …*
  brings it back (after a confirmation, with a backup of the current state).
* **Export:** *File → Export library …* writes JSON (every track field, cues, grid
  markers, mix points, playlists, crates, history) or CSV (track columns), for the
  whole library or the current view. Paths are absolute and relative to the music
  folder, so a move to another computer works. Format: [docs/export-format.md](docs/export-format.md).
* Settings: `<config>/CrateDeck/config.toml` (including `language`)
* Recordings: `<music>/CrateDeck Aufnahmen/`

`<data>`/`<config>` are `%APPDATA%` on Windows, `~/Library/Application Support`
on macOS, and `~/.local/share` or `~/.config` on Linux.

## Further components

* **Real-time priority:** audio output, timecode input and the fallback output run with
  real-time priority (`audio_thread_priority`: MMCSS “Pro Audio” on Windows,
  Mach time constraint on macOS, RTKit/SCHED_FIFO on Linux).
* **Auto-gain:** the background analysis measures each track's loudness according to
  EBU R128 (`ebur128`). When loading, the deck sets the gain to *target − loudness*
  (default −11 LUFS, ±12 dB) – adjustable under *Settings → Library*. The gain knob
  shows the values in its tooltip.
* **realfft:** BPM and key analysis and the DSP stems use real-valued FFTs (half the work).

## License

CrateDeck is free software under the **GNU General Public License v3.0 or
later** (`GPL-3.0-or-later`, see [LICENSE](LICENSE)).

The library crates under `crates/` (`analysis`, `core-audio`, `library`,
`midi`, `stretch`) are licensed under **MIT OR Apache-2.0**
([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)) so other projects
can reuse them; they do not depend on any GPL code. The licenses of all
dependencies are checked by `cargo deny` (`deny.toml`, `deny-libs.toml`) in CI.

Bundled third-party components (Signalsmith Stretch, ONNX Runtime, fonts) and
the note on the AI models – they are **not** shipped but downloaded from Hugging
Face on request – are listed in [THIRD_PARTY.md](THIRD_PARTY.md).
