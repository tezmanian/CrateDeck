# Changelog

All notable changes to CrateDeck are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- **Automix:** plays a queue in time on two decks (A/B, or C/D with four
  decks).
  - **Filling the queue:** “Automix” in the library sidebar (drop tracks on
    it), “Send playlist to Automix”, “Play next” on a track. You can reorder
    the queue by dragging and remove tracks.
  - **Each transition:** the next track is loaded 30 s early, set to its
    mix-in and auto-gained. It starts sample-accurately on the bar of the
    mix-out, synced to the running track. The transition runs beat-accurately
    in the engine. Afterwards the tempo goes back to the original over a few
    bars (or is kept).
  - **Transition kinds:** EQ swap (bass swap in the middle, default),
    crossfade (equal power) or high-pass filter, over 8/16/32/64 beats, with
    optional echo-out.
  - **Tempo too far apart:** more than ±8 % (adjustable) gives a short
    crossfade without sync.
  - **Keylock** stays on.
  - **When you take over:** moving a fader, EQ, filter or the crossfader, or
    pressing play/cue on an Automix deck, pauses Automix at once (“Automix
    paused – take over?”).
  - **End of the list:** stop, repeat the list, or add matching tracks
    (±4 %, harmonic, not played in the last hour).
  - **Display:** AUTOMIX badge in the header, transition bar over the
    waveforms.
  - **Controls:** keyboard/MIDI actions (start/pause, transition now, choose
    next again). MCP tools `automix_status`, `automix_queue_add`,
    `automix_start`, `automix_pause`, `automix_skip`.
- **Mix points:** the analysis finds the first and last audible moment
  (−40 dB below the track's mean level). Mix-in and mix-out lie on bar starts
  of the beatgrid; corrected grids move them along. You can set them by hand
  with the MIX IN / MIX OUT buttons (grid pad mode) or by right-clicking the
  waveform. Manual points win over the analysis. Old libraries load
  unchanged.

- **Four decks:** *View → Number of decks: 2 / 4* (also in the settings,
  saved). With 4 decks each side gets an A/C or B/D switch above the deck (like
  a four-deck controller). You also get four half-height waveforms and a
  four-channel mixer in the order C A B D. Each channel has a crossfader
  assignment (L / thru / R); by default A and C are left, B and D right. The
  library gets Deck C/D load buttons, a deck choice for “Matches deck …”
  (default: sync master) and double-click loading onto the next free deck.
  With 2 decks the interface is unchanged.
- **Sync master:** right-click SYNC → “Set deck X as sync master”, or leave it
  automatic (the playing deck started first). Changing the master never makes
  the other decks jump. The engine skips empty decks.
- **MIDI side switching:** actions “Left side: toggle A/C” and “Right side:
  toggle B/D”; deck controls of a side follow the active deck. LED feedback
  via `[[outputs]]` in the mapping (`side1.deck1`, `side1.deck3`,
  `side2.deck2`, `side2.deck4`). Keyboard actions exist for decks C/D (no
  default keys).
- **MCP:** every deck parameter accepts `"A"`–`"D"` or `0`–`3`;
  `get_status` reports all four decks and `deck_count`.

### Fixed

- Sampler bank ZIP import only accepts plain file names (no drive letters,
  `..` or absolute paths) and at most 200 MB per audio file.

- **Sampler banks:** manager window (bank menu or Settings → Sampler) with new,
  rename, duplicate, delete (with confirmation; at least one bank remains),
  ZIP export with all used audio files and import; unreadable bank files are
  listed instead of crashing. Drag a pad onto another pad to swap (Ctrl/Cmd
  copies), right-click → “Copy to bank …”.
- **Samples:** sample folders (default `<data>/samples`, more in the settings,
  watched for changes), a “Samples” list in the library with duration,
  beats/BPM, categories and use in banks, headphone preview, drag & drop onto
  pads, relinking moved files in all banks, and a slot editor (start/end on the
  waveform, fades, gain with normalise, beats) that never changes the file.
- **Sample recording (loop recorder):** record from the master, a deck or the
  audio input, 1–16 beats in the master tempo (quantized start, exact length)
  or free; saved as FLAC in the sample folder and put on a slot as a synced
  loop. “Take the loop from deck” can save the loop as its own file. MIDI/
  keyboard action and MCP tools `sampler_banks`, `sampler_bank`,
  `sampler_record`; the sample list is part of `sampler_status`.
- **Sampler:** 16 slots in banks (2 pages of 8 pads) as a new pad mode in every
  deck and as an optional bar above the library. One-shot, gate and loop modes,
  loops synced to the master tempo with Signalsmith Stretch (up to 4 at once),
  quantized loop starts on the next beat/bar, retrigger with a short fade. Load by
  click, drag & drop (library track or file) or take the active loop of a deck.
  Own mixer channel (volume, filter, PFL, meter, stop all), not on the crossfader,
  included in recordings, FX units can be routed to it. Banks are TOML files that
  reference the audio files. MIDI/keyboard actions, MCP tools `sampler_status`,
  `sampler_trigger`, `sampler_stop`, `sampler_load`.
- **Stem channels:** volume 0–100 % per stem (drag, mouse wheel, double-click
  100 %), mute remembers the previous volume, a one-knob filter per stem
  (low-pass/high-pass like the channel filter), and acapella/instrumental/drums
  pads that restore the previous state on a second press. Stem controls reset
  for each new track (can be switched off).
- **Effects on single stems:** an FX unit can be routed to chosen stems of a
  deck (right-click its A/B button), e.g. echo only on the vocals; the echo
  rings out after the stem is muted.
- **Key Shift and Key Sync:** move the key of a deck in semitones (−12 … +12)
  independent of the tempo, via the new KEY pad mode (−3 … +3, reset, KEY SYNC),
  the key chip in the deck header (click menu, mouse wheel) or MIDI/keyboard.
  KEY SYNC picks the smallest shift that matches the other deck (harmonic or same
  key, see settings); pressing again resets. Uses Signalsmith Stretch also without
  keylock. Key shift resets for each new track (can be switched off).
- **Played key everywhere:** deck header, waveform info, the “Matches deck A”
  filter, the green key hints in the library and MCP use the key a deck actually
  plays (analysed key + key shift + tempo without keylock); “≈” marks keys more
  than 25 cent off. MCP: new tool `set_key`, `get_status` reports analysed and
  played key and the key shift.
- MIDI-learn targets for volume and filter of every stem, keyboard actions
  “Stem … mute/on”, MCP `set_stems` with `filter` and filter values in
  `get_status`.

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

[Unreleased]: https://github.com/tezmanian/CrateDeck/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/tezmanian/CrateDeck/releases/tag/v0.4.0
