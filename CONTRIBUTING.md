# Contributing to CrateDeck

> **Deutsch:** Beiträge sind willkommen – auf Deutsch oder Englisch. Fehler
> bitte über die Issue-Vorlagen melden (mit Version, Betriebssystem,
> Audiotreiber und einem Ausschnitt aus `cratedeck.log`). Für Code gelten die
> Regeln unten: `cargo fmt`, `cargo clippy` und die Tests müssen grün sein,
> neue Texte laufen über das Übersetzungssystem.

Thanks for helping! Bug reports, controller mappings, translations and code
are all welcome. Issues and pull requests may be written in English or German.

## Building

See the build instructions for Windows, macOS and Linux in
[README.md](README.md#building) (German: [README.de.md](README.de.md#bauen)).
In short: Rust stable ≥ 1.88, on Windows the MSVC toolchain with the Visual
Studio Build Tools, on Linux the packages listed in the README.

## Before you push (and before you open a pull request)

All of these must pass – the CI runs them on Windows, macOS and Linux:

```sh
rustup update stable
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny --workspace check licenses   # if you add or update dependencies
```

`scripts/check.sh` (Linux/macOS) and `scripts/check.ps1` (Windows) run the
first four steps in this order and stop at the first failure.

Update the toolchain first: the CI always uses the newest stable Rust, and
every new Clippy version brings new lints – code that was clean last month can
fail now. Some code exists per operating system (e.g. `src/drives.rs`), so a
clean Clippy run on one system does not cover the others; the CI does. Fix
lints instead of silencing them; an `#[allow(...)]` needs a comment that says
why.

Tests marked `#[ignore]` need a real AI model and are not run in CI.

Please also update `CHANGELOG.md` (section *Unreleased*) for user-visible
changes, and both READMEs if you change behaviour that is documented there.

## Licensing of contributions

- The app (`src/`) is **GPL-3.0-or-later**.
- The library crates in `crates/` are **MIT OR Apache-2.0**. They must not
  depend on GPL code; GPL dependencies may only be added to the app crate.
- By contributing you agree that your contribution is licensed under the
  license of the part of the project you change.

## Real-time rules in the audio callback

The audio engine (`crates/core-audio`, `EngineCore::process` and everything it
calls) runs on the audio driver's thread. Code there must:

- **not allocate** – all buffers are created up front,
- **not lock** – commands arrive through `rtrb` ring buffers, parameters are
  atomics,
- **not do I/O and not log** – publish counters as atomics, the GUI thread logs,
- **not free memory** – replaced track buffers go back to the GUI thread.

A single violation can cause audible dropouts. If you are unsure, ask in the
pull request.

## Texts and translations

The interface is German and English. German is the source language in the
code:

- plain texts: `tr("Deutscher Text")` plus an entry in `src/i18n_en.rs`,
- texts with values: `tf!("{n} Tracks", "{n} tracks", n = n)`.

`cargo test` fails for any `tr("…")` text without an English translation.
Technical DJ terms (BPM, Grid, Downbeat, Tap, Cue, Sync, Loop) stay English.

## Contributing a controller mapping

1. Connect the controller and open *Settings → MIDI*.
2. Start from *Load default mapping* and use *Learn* next to each function,
   then move the control on the controller.
3. Save it with *Save mapping* or *Export …* – the mapping is a TOML file
   (`<config>/CrateDeck/midi/mapping.toml`).
4. Open an issue with the **Controller mapping** template and attach the TOML
   file, the exact device name and the firmware version. Tell us what works
   and what doesn't (jog wheels, LEDs, shift layers).

## Reporting bugs

Use the **Bug report** template. The most useful information is the log file
`cratedeck.log`:

- Windows: `%APPDATA%\CrateDeck\cratedeck.log`
- macOS: `~/Library/Application Support/CrateDeck/cratedeck.log`
- Linux: `~/.local/share/CrateDeck/cratedeck.log`

Audio dropouts are logged there as `WARN`.
