# Changelog

All notable changes to CrateDeck are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- **Network speakers: Sonos and DLNA over UPnP.** New crate `crates/upnp-out` (SSDP search on all interfaces,
  device description, SOAP `AVTransport`/`RenderingControl`, Sonos zone groups with the coordinator, DIDL-Lite, an
  HTTP stream server with a random token and ICY titles, a pretend Sonos for tests). The master is encoded once to MP3
  320 kbit/s and served to all speakers; the Sonos is told to play `x-rincon-mp3radio://…`, other renderers get
  `http://…`; a speaker that stops by itself is started again. One list (name/room, route, status, volume, delay),
  Sonos groups with their rooms, a mode "also the sound card / network only" (headphones stay undelayed), "Network:
  n speakers · about s delay" in the top bar, a network monitor. MCP: `list_network_speakers`,
  `set_network_speakers`, `get_status.network_speakers`. The whole path is tested against the pretend Sonos in CI;
  **no real speaker was available** (`docs/QA.md` 11c, `docs/network-speakers.md`).
- **Settings → Streaming:** the tab "Senden" became **Streaming** and holds everything about streaming in this order:
  network speakers, Go live (Icecast / Shoutcast), the **local stream server** (network card, port, the address to
  copy, listeners, "offer the stream even without a speaker"; MP3 320 kbit/s) and the network monitor (collapsed).
  *Settings → Audio* only links there; a click on the network display in the top bar and "Set up server …" in the
  ON AIR menu open the tab at the right section.
- **HID controllers:** new crate `crates/hid-ctl` (device search every 2 s by vendor/product/usage page/usage/
  interface, one reader/writer thread per device with a time-limited read and a write queue, unplug and replug without
  a restart, recordings of input reports, udev rules `packaging/linux/70-cratedeck-hid.rules` in the tarball and
  AppImage, hints for Linux and macOS permissions; `hidapi`). The Mixxx script layer got the HID interface
  (`incomingData`, `controller.send/sendOutputReport/sendFeatureReport/getInputReport/getFeatureReport`),
  `*.hid.xml` with device ids and settings defaults (`engine.getSetting`), `engine.getSharedData/setSharedData`
  and velocity scratching (`scratch2_enable`/`scratch2`, bundled to one jog call per millisecond). The trial run
  over the 18 Mixxx HID mappings passes for 16; two Mixxx scripts fail on their own (EKS Otus, Traktor F1) – see
  `docs/controllers/mixxx-kompatibilitaet.md`. Screens are not supported. Jog tests with synthetic reports (counters
  with overflow) are even. Settings → MIDI → HID controllers (state, manual mapping, recording). Only tested with
  synthetic reports, no real device; see `docs/hid.md` and `docs/QA.md` 9c.
- **Live input as a deck:** a turntable with a normal record, a CDJ or a synthesizer plays as
  a deck (button LIVE): channel strip with EQ, filter, effects and PFL, LIVE header with the
  tempo, beat dots and delay, rolling waveform, level meter with clip warning, input gain.
  A beat tracker on its own thread (onset envelope, coarse search plus line fit; 124 BPM clicks
  within 4 s to ±0.1 BPM, tempo changes followed) gives BPM and phase; the live deck can be the
  **sync master** (nothing can make it follow). "Monitor direkt" shortens the buffering.
  Greyed out without an input device. See `docs/live-input.md`.
- **Microphone channel:** gain, two-band EQ, on/off (MIC), **talkover** (music lowered by a
  set dB above a threshold, attack/release), clip warning, optionally not in the headphones;
  goes to the master, so recording and broadcast contain it.
- **Timecode, absolute mode:** own decoder for 1 kHz (Serato-compatible), 2 kHz (Traktor-compatible
  MK1/MK2) and 1.3 kHz (MixVibes-compatible) control records: bits from the carrier amplitude,
  LFSR lookup table built at start, position valid after four agreeing windows, bridging of
  short disturbances, re-acquire after a needle lift. Modes Absolute / Relative / Internal per
  deck (switching never jumps), record-end warning 30 s ahead with automatic switch to relative,
  position/quality display and an X/Y scope. Tested with a signal generator (forwards, backwards,
  noise, ±10 % speed, needle lift, bursts of noise); the format constants come from public
  descriptions and are **not yet verified with real vinyl** (`docs/QA.md` 10b).
- **Ableton Link:** tempo and phase shared with other Link apps in both directions (button
  LINK · n, Settings → Sync: quantum, share start/stop, Link as master). A deck without SYNC
  sets the session tempo and phase, a deck with SYNC follows it (phase-locked pitch fader);
  joining never takes over a running session. Built from the submodule `third_party/link`
  with `cc` – no CMake, no libclang; without the submodule the app builds without Link. The
  CI checks out submodules. MCP `get_status.link` has real values. See `docs/sync.md`.
- **MIDI Clock out:** tempo and bars of the sync master to any MIDI outputs (24 PPQN,
  Start on the next bar, Stop, optional Song Position Pointer, latency compensation, CLK button,
  Settings → Sync), planned by pure, tested logic from a snapshot the audio callback writes
  (atomics only); jitter measured below 0.1 ms. The master clock also carries the
  prepared logic for Ableton Link (positions, phase, roles, tempo smoothing) – Link itself
  is not built in yet. See `docs/sync.md`. MCP `get_status` has `midi_clock` and `link`.
- **Live broadcast:** ON AIR sends the master to Icecast 2 (Ogg Opus or MP3,
  PUT with SOURCE fallback, optional TLS) or Shoutcast v1 (MP3). Server
  profiles in *Settings → Streaming*, passwords only in the system keyring,
  connection test, reconnect after 1/2/5/10/30 s, titles of the track that is
  really heard (chained Ogg streams, admin interface for MP3), record while
  broadcasting, MCP `start_broadcast`/`stop_broadcast` (profiles read-only,
  no passwords). See `docs/broadcast.md`.
- **Sandbox:** try anything in the headphones while the audience hears the mix
  unchanged; button, `Ctrl+B`, MIDI target `sandbox`, banner and frame, a
  MASTER shadow line, cue and grid changes kept or discarded on leaving.
  Automix, Mix Point Link and the broadcast titles keep working on the real
  master while the sandbox is on, however long it lasts.
- **Master tap:** one copy of the master for recording and broadcast (and
  later AirPlay), each with its own queue; recording works as before.
- **Controllers plug and play:** ports are watched in the background; a
  device is recognised by name patterns in its mapping (own mappings first,
  then bundled ones in `mappings/`, else MIDI learn), LEDs are set on
  connect and switched off on quit, unplugging and plugging in again work
  without a restart, *Reconnect input* in Settings → MIDI.
- **Mapping format:** Shift layer (release stays on the layer of the press),
  `side1.`/`side2.` targets that follow the A/C, B/D switch, soft takeover
  (±3 %), 14-bit pairs, `ignore` for controls the device handles itself,
  pads as the pad mode says (`sideN.pad_k`, `sideN.pad_mode.*`), `sideN.load`,
  `library.browse`, LED kinds on/off, level and colour (device palette),
  blink, Shift variants; targets are parsed once per mapping. Old mapping
  files load unchanged.
- **Guided learning:** a mapping can list a device's controls; CrateDeck
  asks for one after the other, takes the numbers from the device and
  checks each light.
- **MIDI monitor:** last 200 messages with what they did, pause, copy,
  save as a recording; recordings replay through a mapping in the tests.
- **Hercules DJControl Starlight:** bundled mapping (recognition, control
  list for guided learning, built-in sound card offered after asking),
  `docs/controllers/hercules-djcontrol-starlight.md`, `docs/mappings.md`.
  Now filled with all controls and LEDs from the Hercules support's
  reference (no learning needed, not yet checked on a device).
- **Pioneer DDJ-FLX4:** bundled mapping from the official AlphaTheta MIDI
  list (unverified, feedback welcome), checked against a table of the list
  in the tests.
- **Mixxx mappings (first part of phase 4b):** import of `*.midi.xml` with a
  coverage report (all 144 MIDI mappings of Mixxx `main` can be read; script
  parts are counted, not run yet), export of simple mappings as Mixxx XML
  under GPL-2.0-or-later, the new crate `mixxx-script` (QuickJS with time and
  memory limits, not connected yet), mapping format 2 (channels 1..16 in
  files), `invert`. See `docs/controllers/mixxx-kompatibilitaet.md`.
- **Mixxx translation table closed (end of phase 4b):** hot cue delete, loops of
  every size (`beatloop_N`), loop rolls, effect unit assignment and effect
  slots, effect selector, sidebar stepping, beat light, loop positions, `bpm`.
  New MIDI targets for them (see `docs/mappings.md`). The comparison of native
  and Mixxx mappings now maps both sides to the action they perform and keeps
  only reasoned differences (Starlight 10 of 46, DDJ-FLX4 6 of 56). DDJ-FLX4:
  Shift + Play is a reverse roll and 4 BEAT/EXIT re-enters/exits the loop, as in
  the Mixxx mapping tested on the device. Unpacking a Mixxx release is limited by
  what really arrives (4 MiB per file, 64 MiB and 5000 files in total).
- **Mixxx scripts run (third part of phase 4b):** imported Mixxx mappings with
  scripts now run on their own thread (values from the published status, the
  same targets as native MIDI mappings, scratch, soft takeover, LEDs at most
  30 Hz, `init()`/`shutdown()`, stopped after three errors in a row). The tests
  compare the native Starlight and DDJ-FLX4 mappings with their Mixxx scripts.
  *Load mappings from Mixxx …* (version, confirmation, only `res/controllers`,
  checksums) and export with a generated script.
- **Mixxx scripts (second part of phase 4b):** `crates/mixxx-script` is a sandboxed QuickJS engine with the Mixxx script interface (values, connections, timers, scratch, soft takeover, include), the shared Mixxx libraries, and a trial run of a whole mapping (`init()`, every script function once): 116 of the 144 Mixxx MIDI mappings pass. The import window shows the trial run. Honest coverage numbers: script entries do not count as supported until the script layer is connected to the controls (not done yet).
- **Mapping format:** `pad_mode` and `follow_device_pad_mode` (the pad mode on
  screen follows the mode set on the device), `on_connect`, `on_disconnect`
  and `keep_alive` (raw messages, also SysEx), `base_light` outputs with the
  setting *device / level / off*, `verified`, LED states `pad_<mode>_<k>`,
  targets `jog_seek`, `stutter`, `to_start`, `sync_master`.
- **Preview:** shows "No headphone output set" instead of playing silently.

- **Library backups:** once a day at start a consistent copy of the library
  goes to `backups/library-<date>.sqlite` (the last 5 are kept). *Settings →
  Library → Restore a backup …* lists them with date and number of tracks
  and restores one after a confirmation – the current state is saved first.
- **Full backup as ZIP:** *File → Back up CrateDeck …* (library, `config.toml`,
  MIDI mappings, sampler banks – no music, no stems, with a `manifest.json`)
  and *File → Restore a backup …* (confirmation, the current state is backed
  up first; entry names and sizes are checked like for sampler ZIPs).
- **Library export:** *File → Export library …* as JSON (every track field,
  cues, grid markers, mix points, playlists and crates in order, history;
  versioned format described in `docs/export-format.md`) or CSV (track
  columns), for the whole library or the current view. Paths are written
  absolute and relative to the music folder.
- **Flexible beatgrid (tempo changes inside a track):**
  - **Markers:** a grid can consist of several markers with a constant
    tempo between them. It is continuous at every marker. A grid with one
    marker is the old constant grid, and old libraries load unchanged.
  - **Analysis:** after the tempo search, a beat follower runs over the
    whole track. It finds the best smooth path of the beat deviations
    (deviation and tempo per beat, weighted by how clearly the music
    pulses). If all clearly audible beats are within ±15 ms of a constant
    grid, or of one with a slightly corrected tempo, the track keeps one
    marker. Otherwise markers are set (at most about one per three bars).
  - **Library:** “~” before the BPM marks a variable tempo, the tooltip
    shows the range. The BPM shown is the mean tempo of the track.
  - **Everywhere:** sync follows the local tempo of both decks; a crossed
    marker costs no phase. Quantize, loops, beat jump, hot cues, the
    sampler clock, Automix (mix points, transitions, tempo return), the
    phase bar and the BPM display all use the local tempo. The waveforms
    draw the grid from the markers; GRID mode shows the markers as flags
    with their tempo.
  - **Editing in GRID mode:** the *MARKER* button sets a marker on the
    beat at the play position, removes the nearest one, jumps to the
    previous/next marker, or simplifies the grid to one tempo. Shift, BPM,
    ×2/÷2, tap and typed BPM act on the section at the play position;
    later markers stay where they are in the music. *RESET* asks whether
    to go back to the analysis result or to a constant grid.
  - **Import:** every rekordbox `TEMPO` entry (`Inizio`, `Bpm`, `Battito`)
    and every Traktor grid marker (`CUE_V2 TYPE="4"`, with its `GRID BPM`)
    is taken over.
  - **Control:** keyboard/MIDI actions “Grid: set marker here / remove
    marker / to the previous / next marker”. MCP `set_beatgrid` has
    `add_marker`, `remove_marker`, `simplify` and `reset_constant`;
    `get_status` reports the local tempo, whether the grid is variable,
    its range and its markers.
- **Grid toggle:** the *GRID* button on each waveform (and a keyboard/MIDI
  action) shows or hides the beatgrid in all waveforms. The setting is saved
  and on by default.
- **Beatmatching by hand:**
  - a phase bar per deck (ahead / behind the sync master);
  - the BPM difference to the master next to the BPM;
  - double-click the BPM to type a target BPM, with a hint to switch to
    ±16 % / ±50 % if the pitch range is too small;
  - ◀◀ / ▶▶ pitch-bend buttons.
- **Jog wheel and mouse scratching without timecode:**
  - MIDI actions “Jog touch” (note) and “Jog turn” (relative control) per
    deck. Touched, the record follows the platter with a short smoothing,
    also backwards and on a stopped deck; let go, it spins back up to the
    tempo in about 0.2 s. Turned at the edge, the jog bends the pitch.
  - The step coding is chosen per binding (two's complement, 64 ± n, sign
    bit); steps and seconds per turn per mapping (default 33⅓ rpm = 1.8 s).
  - Holding and dragging the big waveform of a playing deck scratches (can
    be switched off); dragging a paused deck still seeks.
  - Keylock and key shift pause while scratching; slow and backward
    scratches are interpolated without clicks.
- **Slip, loop roll, reverse, censor, brake, spinback:**
  - SLIP: scratches, loops, held hot cues and reverse leave a shadow
    position running at normal speed (in the local tempo of variable
    grids); the deck continues there afterwards, in phase with the sync
    master. The waveform shows the shadow as a thin line.
  - Loop rolls (held) and CENSOR (held, backwards) always return in time.
  - REVERSE plays backwards at the tempo; BRAKE slows to a stop like a
    turntable, SPINBACK spins backwards first. Length 1–4 beats or 0.5–4 s.
  - New pad mode *FX* (Slip, Reverse, Censor, Brake, Spinback, rolls
    1/16–1/4); the LOOP pad mode gets a row of rolls 1/8–1; hot cues play
    while held when SLIP is on. Keyboard/MIDI actions for all of them, MCP
    `deck_control` slip/reverse/brake/spinback.
- **Channel FX with one knob:** Filter, Dub Echo (¼ / ¾ beat, filtered
  repeats), Space (dark / bright reverb), Noise (sweeping filter),
  Gate/Crush (16th gate / bitcrusher) and Pitch (wobble / vibrato). The
  effect is chosen for all channels with a bar in the mixer; centre = off
  and bit-identical to the dry channel, echo and reverb ring out. MIDI
  actions for the choice, MCP `set_master channel_fx` and a status field.
  Cost with four decks: at most +0.5 % of one core (Space).
- **EQ models** (*Settings → Audio*): isolator, classic DJ-mixer EQ
  (+6 … −26 dB) and two bands. Kills stay real kills; switching while
  playing does not click. MCP `set_master eq_model`.
- **Mix Point Link:** links the mix-out of the playing deck with the mix-in
  of the track on another deck; that deck starts on the bar, synced,
  without touching faders or EQ (optional: transition like Automix). Link
  symbol and countdown in beats on both decks, keyboard/MIDI action, MCP
  `link_mix_points`.
- **Library – operation:** multiple selection (Shift/Ctrl/Cmd-click,
  Ctrl/Cmd+A) for every action incl. drag into lists and removing with a
  confirmation; columns chosen by right-click on the header, reordered by
  dragging, widths saved; new columns album, year, comment, clickable rating
  stars, plays, last played, added, format/bitrate, LUFS, colour, cover.
- **Search syntax** with fields (`bpm:120-128`, `key:8A~`, `rating:>=4`,
  `added:<30d`, `-artist:x`, `"phrase"`, …) as a pure parser, help popup and
  warnings for unknown fields; 50 000 tracks filter and sort in a few ms.
- **Covers** read in the background into a thumbnail cache, shown in the deck
  header and as a column.
- **Missing files:** greyed with a symbol, own filter, *Locate file …* and
  *Search folder …* (by name, length and size; cues, lists and history stay).
  Files moved inside watched folders keep their track; the watcher follows
  new and renamed folders.
- **Tag editor** for one or many tracks (only changed fields); optional
  *Write tags into files* (off by default) through a verified copy, never
  for a track loaded on a deck.
- **Nested playlist folders** (create, rename, delete – content moves up,
  drag to move); rekordbox and Traktor folders are taken over.
- **Folder view** of the music folders with *incl. sub folders*; import asks
  for collection only / folder view / mirrored crates; mirrored crates stay
  connected (new files added, nothing removed, *Disconnect*).
- **Smart playlists** with rules in the search syntax, all/any, sort, limit.
- **Duplicates** window: normalised title and artist, length ±2 s, optional
  loudness fingerprint; merging keeps list entries, cues, rating and plays.
- **History sessions** (new after 2 h or by hand), save as playlist, text
  track list export.
- **Export as M3U8 and rekordbox XML** (cues, grid markers, folders) with a
  round-trip test.
- **External drives:** drive id per music folder (Windows volume serial,
  Linux FS UUID, macOS volume UUID), background check every 3 s, status
  *not connected* distinct from *missing*, filter *Connected drives only*,
  “Drive ‘X’ is not connected” on load, watcher restart and quick sync with
  a “n new tracks” notice on reconnect, automatic path rewrite for a new
  drive letter / mount point (tracks, crates, folder view, sample folders,
  sampler banks), analysis and stem jobs pause and resume.
- **Suggestions panel** next to the table (same scoring as the MCP tool
  `suggest_next_tracks`).
- **Preview player** in the library: Space or ▶ in a row, headphones only
  (own engine voice, no sync, no FX, never on the master), starts at the
  first hot cue or ~30 %; a seeking segment decoder starts it in well under
  150 ms; small overview with phrases and vocals to jump in.
- **Phrase analysis:** intro, build-up, drop/main, break and outro from the
  beatgrid and the energy per 8 bars, shown as bands in the deck overview;
  Automix mix points from intro end / outro start when not set by hand;
  optional hot cues on phrase borders (empty slots only).
- **Vocal regions** from the vocal stem (when stems exist), marked in the
  deck overview; search `vocals:intro`, `vocals:none`, `vocals:yes`.
- **MCP:** `search_library` understands the field syntax; `list_playlists`
  and `get_playlist` read smart playlists and folders (read only – no
  deleting tracks, no tag writing).

### Changed

- **Timecode mode per deck** (absolute / relative / internal) is saved and restored at start; without a signal the deck
  runs internally until one comes.
- **Inputs** (timecode turntable, live deck, microphone per channel pair) are assigned in Settings → Audio → Inputs;
  Settings → Timecode links there. Old settings load unchanged.
- HID: mappings without device ids (the Hercules ones) are marked "choose by hand"; the udev rules open the Hercules
  vendor id 06f8 as a whole (source: Mixxx's own rules). `getInputReport` stays empty until `hidapi` releases it
  (documented, with the mappings that use it).
- Library database schema 4 (migrations 3 and 4: year, colour, format,
  bitrate; playlist folders, smart playlists, history breaks, drives). Older
  libraries load unchanged.
- Library database schema 5 (phrases, vocal regions, overview) and JSON
  export format 3 (track fields `phrases`, `vocals`, `overview`); version 1
  and 2 files still load.
- JSON export format version 2 (adds folders, smart playlists, sessions,
  drives, folder view); version 1 files still load.
- **The library is stored in SQLite** (`library.sqlite`) instead of redb:
  real tables for tracks, hot cues, grid markers, lists with their entries,
  history, folders and settings, foreign keys with cascades, WAL mode, a
  numbered schema migration list in `PRAGMA user_version` (a database of a
  newer version is only read, never changed). Changes are written by a
  background writer – single changes at once in short transactions (under
  1 ms), bulk changes together. Loading 50 000 tracks takes about 0.15 s.
- **Takeover of the old library:** at the first start an existing
  `library.redb` is copied into SQLite in one transaction and the counts of
  tracks, lists, entries, cues, markers and history are compared before it is
  committed (50 000 tracks: about 0.5 s; a progress window appears after one
  second). The old file stays as `library.redb.bak`. Entries that cannot be
  read are kept in the table `unreadable` instead of being dropped. If the
  takeover fails nothing is changed: CrateDeck keeps working with the old
  file, shows a notice with the log path and tries again at the next start.
  The redb code is only kept for this takeover and will be removed two
  releases after 0.6.
- **Minimum Rust version 1.89** (needed by `rusqlite` 0.43, whose bundled
  SQLite 3.54 fixes RUSTSEC-2026-0459).
- **Mixer:** the PFL button sits next to the channel knob, and the channel
  knob is labelled after the chosen channel effect.
- **Keyboard:** a momentary key now releases exactly the action it pressed
  (before, `1` and `Shift+1` could release the other deck's hot cue).

### Removed

- **AirPlay.** The AirPlay 1 sender (`crates/airplay`), its settings, the "Try AirPlay 1 anyway" switch, the
  `list_airplay_devices`/`set_airplay_outputs` MCP tools and the AirPlay fields of `get_status` are gone, together
  with the dependencies only it used (`rsa`, `mdns-sd` and others). Sonos and DLNA go over UPnP; **AirPlay 2 is not
  planned.** Settings files with old AirPlay entries load unchanged; the entries are ignored. The mode "network only
  (sound card: headphones only)", the master tap and the option "use no audio device" stay.

### Fixed

- **Live deck and microphone in the sandbox:** with the sandbox on they fell silent on the master. The real core now
  reads the inputs (live decks, microphone, talkover) in every case, once per block, and hands the sandbox core a
  copy of the block; the master is bit-identical with and without the sandbox (test), the talkover keeps working, the
  headphones hear the live deck. The real-time allocation test runs a live deck, microphone and sandbox together.
- **Selection with hidden tracks:** tracks hidden by the search or a filter
  left the selection only visually – remove, tag editing and add-to-list
  could act on them. Actions now only use the visible selection; the
  counter and the remove confirmation show its exact size.
- **Drive back under a new letter:** paused analysis and stem jobs now
  resume and the quick sync (“n new tracks”) runs at the new path.
- **Merging duplicates** now moves history entries and the saved Automix
  queue to the kept track (in one transaction); old sessions no longer
  lose entries.
- **The beatgrid was barely visible outside the GRID pad mode.** Bar lines
  are now about 50 % opaque (1.5 px) and beats about 23 %. Visibility no
  longer depends on the pad mode. Only GRID mode edits the grid and numbers
  the beats.
- **Synced waveforms did not run in parallel.** The waveforms are now drawn
  in real time (pixels per track second = zoom ÷ playback rate). Synced decks
  have equally wide beats, scroll at the same speed and their grids line up.
  Markers, loops, mix points and mouse seeking use the same conversion. The
  sound was always in sync. A 3-minute test now proves it: 86 BPM brought to
  96 BPM stays within 3.1 ms, with every keylock mode and with tempo changes.
- **Simple keylock (Signalsmith switched off) moved the beats** by up to
  ±22 ms (measured 33 ms against the other deck): its delay kept sweeping
  between 0 and 45 ms. It now uses grains with a constant latency, aligned by
  correlation, and the deck reads ahead by that latency. Measured offset: at
  most 3.1 ms.

## [0.5.0] - 2026-12-xx

Since 0.4.0, CrateDeck has gained stem channels, key shifting, a sampler,
four decks and Automix. This release also makes it sturdier: crashes leave a
log, a lost audio device can be reconnected, and broken files are refused
cleanly.

### Added

- **Stem channels:** volume and a filter per stem (vocals, drums, bass,
  melody), acapella/instrumental/drums pads, effects on single stems (e.g.
  echo only on the vocals).
- **Key Shift and Key Sync:** change the key of a deck by semitones without
  changing the tempo. KEY SYNC matches the other deck with the smallest shift.
  The played key is shown everywhere (deck, library hints, “Matches deck”).
- **Sampler:** 16 pads in banks with one-shot, gate and synced loops, its own
  mixer channel, and a bank manager with ZIP import/export. Sample folders
  and a slot editor. Record samples from the master, a deck or the input,
  in time.
- **Four decks:** *View → Number of decks: 2 / 4*. Each side gets an A/C or
  B/D switch, and the mixer has four channels with crossfader assignment.
  You can choose the sync master. MIDI side switching has LED feedback. With
  2 decks everything looks as before.
- **Automix:** plays a list on its own and mixes in time. Transitions are EQ
  swap, crossfade or filter, over 8–64 beats, with optional echo-out. The
  tempo returns to the original afterwards. Mix-in/mix-out come from the
  analysis or are set by hand. Touching a control on an Automix deck pauses
  it.
- **Controllers and AI assistants:** MIDI-learn and keyboard actions for all
  of the above. New MCP tools for keys, stems, sampler and Automix.
- **After a crash:** the cause and a backtrace are written to the log, and
  the next start shows a notice with the path of the log file.
- **Audio device unplugged:** CrateDeck keeps running, shows “Audio device
  disconnected – reconnect” and opens the device again on a click. Loaded
  tracks keep their positions.
- CI can be started by hand. CI also checks security advisories.

### Changed

- Files longer than 2 hours are refused with a clear message (tracks are
  kept in memory).
- Updated `zip` (9.x) and `quick-xml` (0.42), which fixes the published
  security advisories in both.

### Fixed

- **Settings from 0.3.0/0.4.0 load completely.** Their timecode settings
  store two decks. The four-deck code before this release could not read
  them and would have reset all settings. Decks C/D now get defaults. An
  unreadable settings file is kept as `config-unreadable.toml` instead of
  being overwritten.
- Settings could not be saved when a timecode deck was switched off (TOML
  has no “empty” list entries).
- A decoder crash on a broken audio file no longer leaves the deck stuck on
  “Loading …”. Empty files and overlong files get a clear message. A
  cut-off file plays the part that is there.
- Sampler bank ZIP import only accepts plain file names and at most 200 MB per
  file.

## [0.4.0] - 2026-12-04

First public release: CrateDeck can be downloaded as ready-made packages for
Windows, macOS and Linux, built from source, and bugs can be reported through
the issue templates.

### Added

- **New main view:** mirrored decks with the pitch fader on the outside, one
  header line per deck (title, key, BPM, remaining time), a 2×4 pad grid with
  the modes Hot Cue, Loop, Stems, Jump and Grid, stems as mini channels with
  level meters and mute, BPM/key/sync shown directly in the waveforms, and a
  compact mixer.
- **Library:** columns for the deck a track is loaded on and for its stem
  status, keys that mix harmonically with deck A shown in green, and the
  filters “Matches deck A” and “Only with stems”.
- **Beatgrid correction:** fix BPM and beatgrid by hand – downbeat/beat here,
  shift ±1/10 ms, BPM ±0.01/0.1 around the play position, ×2/÷2, tap tempo,
  typed BPM, reset and lock. Corrected grids are saved and never overwritten
  by the analysis or a Rekordbox/Traktor import. Also available as shortcuts,
  MIDI-learn targets and MCP tool `set_beatgrid`.
- **AI stems:** stem separation with Demucs v4 (HTDemucs / HTDemucs FT) through
  ONNX Runtime. Models are downloaded from Hugging Face on request (not shipped)
  and checked with SHA-256. Stems can be precomputed for tracks, playlists or
  the whole collection and are stored losslessly; without a model the built-in
  DSP separation is used.
- **High-quality keylock** with Signalsmith Stretch (the light built-in pitch
  shifter remains as a fallback).
- **Auto-gain:** loudness measured per track (EBU R128); the gain is set to a
  target loudness on load.
- **MCP server** so AI assistants (e.g. Claude) can search the library, load
  tracks and operate decks, mixer, effects and recording – local only.
- **Languages:** the interface is available in German and English (follows the
  system language, switchable under View → Language); README in both languages.
- **Real-time priority** for the audio thread, and a “Components” tab that
  shows which optional parts are active and what is used instead.
- Release packages for Windows (zip), macOS (dmg, Apple Silicon) and Linux
  (tar.gz with desktop entry and icons), each with SHA-256 checksums.

### Changed

- **Renamed from RustDeck to CrateDeck** with a new logo and app icon. Settings,
  library, stem cache and AI models are taken over automatically from the old
  `RustDeck` folder on first start (as a copy; the old folder is kept).
- Fixed-width columns in the top bar and status bar, so changing numbers no
  longer make the layout jump.
- **License:** the app is now GPL-3.0-or-later; the library crates under
  `crates/` stay MIT OR Apache-2.0.

### Fixed

- The zoom slider in the View menu no longer jumps while dragging.

## [0.3.0] - 2026-12-04

Internal development version (not released): two decks, mixer with 3-band EQ
and filter, scrolling waveforms, BPM/beatgrid/key analysis, sync, hot cues,
loops, effects, headphone cueing, MIDI learn, recording, timecode vinyl (DVS),
DSP stem separation and Rekordbox/Traktor import.

[Unreleased]: https://github.com/tezmanian/CrateDeck/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/tezmanian/CrateDeck/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/tezmanian/CrateDeck/releases/tag/v0.4.0
