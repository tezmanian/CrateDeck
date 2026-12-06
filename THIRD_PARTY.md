# Third-party components

CrateDeck is licensed under **GPL-3.0-or-later** (see `LICENSE`). The library
crates under `crates/` (`analysis`, `core-audio`, `library`, `midi`, `stretch`)
are licensed under **MIT OR Apache-2.0** (see `LICENSE-MIT`, `LICENSE-APACHE`).

This file lists third-party parts that are shipped with or loaded by CrateDeck
beyond the ordinary Rust crates. The licenses of all Rust dependencies are
checked with `cargo deny` (`deny.toml`, `deny-libs.toml`); `cargo deny list`
prints the complete list.

## Bundled code

| Component | License | Where | Notes |
|---|---|---|---|
| [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch) (time stretching / keylock) | MIT | `crates/stretch/cpp/signalsmith-stretch`, `crates/stretch/cpp/signalsmith-linear` | License texts: `LICENSE.txt` in each folder. Compiled into the app. |
| C wrapper for Signalsmith Stretch, based on [signalsmith-stretch-rs](https://github.com/colinmarc/signalsmith-stretch-rs) | MIT | `crates/stretch/cpp/wrapper.*` | `crates/stretch/cpp/WRAPPER-LICENSE.md` |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) (AI stem separation) | MIT | linked into the app | Prebuilt library downloaded by the `ort` crate at **build time** and linked statically. |
| [LAME](https://lame.sourceforge.io/) (MP3 encoding for live broadcast) | LGPL-2.0-or-later (bindings `mp3lame-sys`/`mp3lame-encoder` LGPL-3.0) | compiled into the app by `mp3lame-sys` | LGPL, combined with the GPL app. |
| `mdns-sd`, `rsa`, `aes`, `cbc`, `md-5` (AirPlay output: discovery, key wrap, encryption, password digest) | MIT or Apache-2.0 | Cargo dependencies | Permissive; checked with `cargo deny`. |
| [QuickJS](https://bellard.org/quickjs/) via `rquickjs` (JavaScript of Mixxx mappings, `crates/mixxx-script`) | MIT | Cargo dependency, compiled in | Not yet connected to the app. |
| `thread-priority` (raised priority of the MIDI Clock thread) | MIT | Cargo dependency | Permissive; checked with `cargo deny`. |
| [Ableton Link](https://github.com/Ableton/link) (tempo and phase shared on the network; submodule `third_party/link`, tag Link-3.1.5, official C extension `abl_link`) | GPL-2.0-or-later (alternatively proprietary) | compiled into the app by `build.rs` with `cc` | GPL-2.0-or-later is compatible with the GPL-3.0-or-later app. "Ableton Link" is a name of Ableton AG; guidelines in `third_party/link/Ableton Link Guidelines.pdf`. |
| [ASIO standalone](https://github.com/chriskohlhoff/asio) (network I/O of Link; submodule of Link) | Boost Software License 1.0 | compiled with Link | |
| `cc` (build dependency, compiles the C++ of Link) | MIT or Apache-2.0 | build.rs | `cargo deny` covers Cargo crates only; the licences of Link and ASIO are named here. |
| Mixxx controller mappings used as **test data** (`tests/data/mixxx/`) | GPL-2.0-or-later | tests only, not shipped | Origin and authors in `tests/data/mixxx/README.md`. The shared Mixxx scripts are in `mappings/mixxx/lib/` (see below). |
| Mixxx shared controller scripts `common-controller-scripts.js` (GPL-2.0-or-later), `midi-components-0.0.js` (GPL-2.0-or-later, Be), `lodash.mixxx.js` (lodash, MIT) | as named | `mappings/mixxx/lib/`, unchanged with their headers, built into `crates/mixxx-script` | From the Mixxx repository, `res/controllers`, `main` at commit `b4c56cd08cabbdab3662178ce5eac29dcd35ee02` (2026-12-06). |
| [`hidapi`](https://github.com/ruabmbua/hidapi-rs) (Rust binding, `crates/hid-ctl`; HID access for HID controllers) | MIT (the bundled C library hidapi is used under its BSD-style licence option) | Cargo dependency, compiled in (Linux `hidraw` via `libudev`, Windows and macOS system HID) | Maintained (2.6.x); checked with `cargo deny`. |
| Mixxx shared HID script `common-hid-packet-parser.js` (GPL-2.0-or-later, Mixxx contributors) | GPL-2.0-or-later | `mappings/mixxx/lib/`, unchanged, built into `crates/mixxx-script` | From the Mixxx repository, `res/controllers`, `main` at commit `b4c56cd08cabbdab3662178ce5eac29dcd35ee02` (2026-12-06). |
| Mixxx HID mapping `Traktor Kontrol S2 MK3.hid.xml` and `Traktor-Kontrol-S2-MK3-hid-scripts.js` (Michael Schmidt and contributors) used as **test data** (`tests/data/mixxx/`) | GPL-2.0-or-later | tests only, not shipped | Same commit as above. The other HID mappings are only used for a trial run by hand (`survey_hid`), not copied into the repository. |
| [opus-rs](https://github.com/restsend/opus-rs) (Ogg Opus encoding, a Rust port of libopus) | BSD-3-Clause | crate | Output checked against libopus. |

## Fonts

| Font | License | Where |
|---|---|---|
| [Inter](https://rsms.me/inter/) | SIL Open Font License 1.1 | `assets/fonts/Inter-*.ttf`, license `assets/fonts/Inter-OFL.txt` |
| [JetBrains Mono](https://www.jetbrains.com/lp/mono/) | SIL Open Font License 1.1 | `assets/fonts/JetBrainsMono-*.ttf`, license `assets/fonts/JetBrainsMono-OFL.txt` |
| egui default fonts (Ubuntu Light, Hack, Noto Emoji, emoji-icon-font) | SIL OFL 1.1, Ubuntu Font Licence 1.0, MIT/Apache-2.0 | crate `epaint_default_fonts` |

The fonts are embedded into the program file as data. The SIL OFL explicitly
allows bundling fonts with any software; the fonts themselves stay under their
own licenses and may not be sold on their own. The FSF lists the OFL as a free
license that is not compatible with the GPL *as a code license*; using OFL
fonts as data in a GPL program is common practice. This is noted in `deny.toml`
as a reviewed exception.

## Other data

| Component | License | Notes |
|---|---|---|
| Mozilla root certificates (crates `webpki-roots`, `webpki-root-certs`) | CDLA-Permissive-2.0 | Used for HTTPS (model download; ONNX Runtime download at build time). |
| Windows clipboard support (crates `clipboard-win`, `error-code`) | Boost Software License 1.0 | GPL-compatible according to the FSF. |

## AI models – not included

The AI models for stem separation are **not** shipped with CrateDeck and are
not part of this repository. They are downloaded on request (Settings →
Components) from Hugging Face into the user data folder and checked with
SHA-256:

- HTDemucs / HTDemucs FT (ONNX export): <https://huggingface.co/smank/htdemucs-onnx> – see the
  license stated on that page (MIT at the time of writing).
- Based on Demucs by Meta AI Research: <https://github.com/facebookresearch/demucs> (MIT).

Please check the model license on Hugging Face before redistributing models.
