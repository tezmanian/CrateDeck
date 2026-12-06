<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/cratedeck-logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/branding/cratedeck-logo-light.svg">
    <img alt="CrateDeck" src="assets/branding/cratedeck-logo-dark.svg" height="72">
  </picture>
</p>

<p align="center"><a href="README.md">English</a> · <b>Deutsch</b></p>

<p align="center">
  <a href="https://github.com/tezmanian/CrateDeck/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/tezmanian/CrateDeck/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="Lizenz: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
</p>

# CrateDeck

> Früher „RustDeck“. Beim ersten Start übernimmt CrateDeck Einstellungen,
> Bibliothek (`library.redb`), Stem-Cache und KI-Modelle aus dem alten Ordner
> `RustDeck` (Kopie, der alte Ordner bleibt erhalten und kann danach gelöscht
> werden). Das Log (`cratedeck.log`) vermerkt die Übernahme.

Plattformübergreifende DJ-Software (Windows, macOS, Linux) in Rust. Sie hat zwei
oder vier Decks und einen Mixer mit 3-Band-EQ und Filter. Die Waveforms werden
auf der GPU gezeichnet, BPM, Beatgrid und Tonart werden automatisch erkannt.

Außerdem bietet sie:

* Sync, Hot Cues, Loops und Effekte
* Stem-Trennung mit Lautstärke, Filter und Effekten pro Stem
* Key Shift und Key Sync
* einen Sampler mit 16 Pads, Bänken und Loop-Aufnahme
* Automix
* Kopfhörer-Vorhören, MIDI-Learn, DVS und Aufnahme
* eine durchsuchbare Musikbibliothek

![Layout](shots/now.png)

| Vier Decks | Sampler | Automix |
|---|---|---|
| ![Vier Decks](shots/four-decks.png) | ![Sampler](shots/sampler.png) | ![Automix](shots/automix.png) |

## Herunterladen

Fertige Pakete gibt es unter [Releases](https://github.com/tezmanian/CrateDeck/releases)
(Prüfsummen in `SHA256SUMS.txt`):

| System | Datei | Start |
|---|---|---|
| Windows 10/11 (x64) | `CrateDeck-<version>-windows-x64.zip` | entpacken, `cratedeck.exe` starten |
| macOS (Apple Silicon) | `CrateDeck-<version>-macos-arm64.dmg` | öffnen, `CrateDeck.app` nach *Programme* ziehen |
| macOS (Intel) | `CrateDeck-<version>-macos-x64.dmg` | wie oben (wenn im Release vorhanden) |
| Linux (x64) | `CrateDeck-<version>-linux-x64.tar.gz` | entpacken, `./cratedeck` oder `./install.sh` (Startmenü + Icons) |

**macOS – erster Start:** Die App ist noch nicht signiert. Beim ersten Mal
`CrateDeck.app` mit Rechtsklick → *Öffnen* starten und bestätigen, oder nach der
Warnung unter *Systemeinstellungen → Datenschutz & Sicherheit* → *Trotzdem öffnen*.
**Windows:** SmartScreen kann vor unbekannten Programmen warnen → *Weitere
Informationen* → *Trotzdem ausführen*.
**Linux:** benötigt ALSA (`libasound2`), X11 oder Wayland und OpenGL/Vulkan.

Fehler melden und mitmachen: [CONTRIBUTING.md](CONTRIBUTING.md), Änderungen:
[CHANGELOG.md](CHANGELOG.md). Nach einem Absturz zeigt CrateDeck beim nächsten Start den Pfad
zur Logdatei (`cratedeck-crash.log`) – bitte einer Fehlermeldung beilegen.
Manueller Testdurchlauf vor einem Release: [docs/QA.md](docs/QA.md).

## Funktionsumfang

| Phase | Inhalt | Status |
|------|--------|--------|
| 1 – MVP | 2 Decks, Drag & Drop aus der Bibliothek, Play/Pause, CDJ-Cue, Klick-Seek in den Waveforms, Pitch ±8/16/50 % mit Keylock, Mixer (Gain, 3-Band-EQ mit Kill, Kanalfader, Crossfader mit Kurve, Master, Peak-Meter), BPM + Beatgrid, SYNC (Tempo + Phase), scrollende 3-Band-Waveform + Übersicht, Bibliothek (Ordner-Import, Tabelle, Sortieren, Sofortsuche), Audiogeräte-Einstellungen | ✅ |
| 2 – Performance | 8 farbige Hot Cues pro Deck (gespeichert), Auto-Loop 1/32–32, Loop In/Out, ½/2×, Beat Jump, Kopfhörer-PFL mit Cue/Master-Mix (separates Kanalpaar oder Split-Modus), Tonart in Camelot mit Harmonic-Mixing-Farben, Playlists, Crates, Verlauf, Automix (Übergänge im Takt mit automatischen Mix-Punkten) | ✅ |
| 3 – Effekte & Controller | 2 FX-Einheiten (Filter, beat-synchrones Echo, Reverb, Flanger, Phaser, Bitcrusher), Sweep-Filter pro Kanal, MIDI-Learn + speicherbare Mappings (TOML), Aufnahme WAV/FLAC | ✅ |
| 4 – Erweiterungen | Import Rekordbox-XML / Traktor-NML (inkl. Cues, Beatgrid, Playlists) | ✅ |
| | Timecode-Vinyl (DVS), relativer Modus: 1 kHz / 2 kHz / 1,3 kHz Träger, 33/45 U/min, Scratchen, Rückwärts, Nadel-Lift-Erkennung (*Einstellungen → Timecode*, Taste VINYL pro Deck) | ✅ |
| | Timecode absoluter Modus (Nadelposition = Trackposition) für 1 kHz, 2 kHz MK1/MK2 und 1,3 kHz, Absolut/Relativ/Intern pro Deck, Plattenende-Warnung, X/Y-Scope – mit Signalgenerator getestet, **noch nicht mit echter Platte** (`docs/live-input.md`) | ✅ |
| | Live-Eingang als Deck (Plattenspieler, CDJ, Synthesizer): Kanalzug, PFL, laufende Wellenform, Live-Beat-Tracker (BPM + Phase), kann den Sync führen; Mikrofonkanal mit EQ und Talkover (`docs/live-input.md`) | ✅ |
| | Vier Decks (*Ansicht → Anzahl Decks*): Umschalter A/C und B/D pro Seite, 4-Kanal-Mixer C A B D mit Crossfader-Zuordnung, wählbarer Sync-Master, MIDI-Seitenumschaltung mit LED-Rückmeldung | ✅ |
| | Sampler: 16 Slots (2 Seiten à 8 Pads), One-Shot/Gate/Loop, Sync-Loops (Signalsmith), quantisierter Start, eigener Mixer-Kanal; Bankverwaltung mit ZIP-Import/-Export, Sample-Ordner, Slot-Editor, Loop-Aufnahme von Master/Deck/Eingang | ✅ |
| | Stem-Kanäle: Lautstärke, Filter und Effekte pro Stem, Pads für Acapella/Instrumental/Drums | ✅ |
| | Key Shift (±12 Halbtöne, unabhängig vom Tempo) und Key Sync zum anderen Deck; überall gilt die gespielte Tonart | ✅ |
| | Stem-Trennung (Vocals, Drums, Bass, Melodie + Acapella/Instrumental) – DSP-Verfahren ohne KI-Modell, dazu KI (Demucs) über ONNX Runtime, siehe unten | ✅ |
| | Oberflächensprachen Deutsch / Englisch (`tr(…)` + `src/i18n_en.rs`, Test meldet fehlende Übersetzungen) | ✅ |
| | Beatgrid und BPM manuell korrigieren (konstantes Raster): Downbeat/Beat hier, Raster ±1/10 ms, BPM ±0,01/0,1 um die Abspielposition, ×2/÷2, Tap Tempo, BPM eintippen, Zurücksetzen, Sperren – gespeichert in der Bibliothek, von Analyse und Import nicht überschrieben | ✅ |
| | Flexible Raster mit Tempowechseln: Marker aus der Analyse (Beat-Verfolgung), aus rekordbox/Traktor oder von Hand; Sync, Loops, Quantize und Automix folgen dem lokalen Tempo | ✅ |
| | Jogwheel- und Maus-Scratchen ohne Timecode, Slip-Modus, Loop-Rolls, Reverse, Censor, Brake, Spinback | ✅ |
| | Kanal-FX mit einem Regler (Filter, Dub Echo, Space, Noise, Gate/Crush, Pitch), EQ-Modelle (Isolator, klassisch, 2 Bänder), Mix Point Link | ✅ |
| | Bibliothek: Mehrfachauswahl, freie Spalten, Feld-Suchsyntax, Cover, fehlende Dateien und getrennte Laufwerke, Tag-Editor (optional in die Dateien), verschachtelte Playlist-Ordner, Ordneransicht und gespiegelte Crates, Smart Playlists, Duplikate, Verlaufs-Sitzungen, Export als M3U8 und rekordbox-XML, Vorschläge | ✅ |
| | Phrasen-Erkennung (Intro, Aufbau, Drop, Break, Outro) für Automix-Mix-Punkte und optionale Hot Cues; Gesangsstellen aus dem Vocal-Stem; Vorhörplayer (Kopfhörer) in der Bibliothek | ✅ |
| | Signierte Pakete (macOS-Notarisierung, Windows-Codesignatur) | offen |

## Bauen

Voraussetzung: **Rust stable ≥ 1.89** (`rustup`, <https://rustup.rs>).

```sh
cargo build --release        # Programm bauen
cargo run --release          # starten
cargo test --workspace       # alle Unit-Tests (DSP, Analyse, Bibliothek, MIDI …)
cargo clippy --workspace --all-targets   # ohne Warnungen
cargo fmt --all
```

`cratedeck --screenshot bild.png` startet mit Demo-Inhalten, rendert ~120 Frames,
speichert ein Bildschirmfoto und beendet sich.

### Windows

* **Erforderlich:** Toolchain `stable-x86_64-pc-windows-msvc` mit den
  „Visual Studio Build Tools“ (C++-Workload). ONNX Runtime (KI-Stems) wird beim
  ersten Build automatisch als vorgebaute Bibliothek geladen und statisch gelinkt.
* Die GNU-Toolchain reicht für die KI-Stems nicht mehr (ONNX Runtime gibt es dafür
  nicht vorgebaut).
* Audio-Treiber: **WASAPI** ist immer dabei.
* **ASIO** (niedrigste Latenz mit Pro-Audio-Interfaces):
  1. ASIO-SDK von Steinberg herunterladen und entpacken,
  2. Umgebungsvariable `CPAL_ASIO_DIR` auf den SDK-Ordner setzen,
  3. LLVM/Clang installieren (für `bindgen`, `LIBCLANG_PATH` setzen),
  4. `cargo build --release --features asio`.
  Danach erscheint „ASIO“ unter *Einstellungen → Audio → Treiber*.
* Icon, Produktname und Beschreibung werden per `build.rs` (Crate `winresource`)
  in `cratedeck.exe` eingebettet.

### macOS

```sh
xcode-select --install       # Command Line Tools
cargo build --release
```

Audio über **CoreAudio**. Beim ersten MIDI-Zugriff fragt macOS ggf. nach
Berechtigungen. App-Bundle `CrateDeck.app` (Icon `cratedeck.icns`, Bundle-ID
`org.cratedeck.CrateDeck`): `packaging/macos/make-app.sh` oder `cargo bundle --release`.

### Linux

Benötigte Pakete (Debian/Ubuntu):

```sh
sudo apt install build-essential pkg-config libasound2-dev libudev-dev \
    libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
    libgl1-mesa-dev libvulkan1 libdbus-1-dev
cargo build --release
```

Fedora: `alsa-lib-devel systemd-devel libxkbcommon-devel wayland-devel libX11-devel`.
Audio über **ALSA** (PipeWire/PulseAudio über deren ALSA-Plugin). **JACK**:
`libjack-jackd2-dev` installieren und `cargo build --release --features jack`.

Installation mit Startmenü-Eintrag und Icons (`share/applications/cratedeck.desktop`,
`share/icons/hicolor/<Größe>/apps/cratedeck.png`): `packaging/linux/install.sh [PREFIX]`
(Standard `~/.local`).

## Bedienung (Kurzfassung)

* **Musik laden:** *Datei → Ordner importieren* oder Ordner/Dateien ins Fenster
  ziehen. Neue Dateien in importierten Ordnern werden automatisch erkannt.
  Ohne eigene Musik: *Datei → Demo-Tracks erzeugen*.
* **Track auf ein Deck:** aus der Tabelle auf Deck oder Waveform ziehen,
  Doppelklick (freies Deck) oder Rechtsklick-Menü.
* **CUE (CDJ-Verhalten):** pausiert → setzt den Cue-Punkt; auf dem Cue-Punkt
  gehalten → Vorhören, loslassen springt zurück; während der Wiedergabe → zurück
  zum Cue und Stopp; CUE halten + PLAY → läuft weiter.
* **Hot Cues:** leeres Pad setzt, gesetztes Pad springt; Rechtsklick/Shift löscht.
* **SYNC:** gleicht Tempo und Beat-Phase an das laufende Deck an (bleibt gekoppelt).
* **Beatgrid korrigieren:** Pad-Modus **GRID** im Deck. *DOWNBEAT* macht die
  Abspielposition zur 1 des Takts, *BEAT* legt nur den nächsten Beat dorthin,
  *−1 ms / +1 ms* verschiebt das Raster (Shift: 10 ms), *BPM −/+* ändert das Tempo
  um 0,01 (Shift: 0,1) – der Beat unter der Abspielposition bleibt dabei stehen –,
  *÷2 / ×2* korrigiert halbe/doppelte Erkennung. Darunter *TAP* (ab 4 Taps, nach 2 s
  Pause neu), *RESET* (zurück zur Analyse) und *LOCK*. Im GRID-Modus zeigt die große
  Waveform Taktstriche mit 1–4 und lässt sich mit der Maus ziehen, um das Raster zu
  verschieben (Shift = fein). Im GRID-Modus öffnet ein Klick auf die BPM im
  Deck-Kopf die Eingabe.
  Jede Korrektur wird sofort gespeichert und das Raster gesperrt (Schloss neben der
  BPM und in der Bibliothek; Rechtsklick → *Grid sperren/entsperren*). Die Analyse
  aktualisiert bei gesperrten, manuellen oder aus Rekordbox/Traktor importierten
  Rastern nur Tonart und Lautheit. Läuft SYNC, gleicht der Follower seine Phase nach
  der Änderung einmal neu an. Tastatur/MIDI: Aktionen „Grid: …“ und „Tap Tempo“
  (Standard: `Alt+T`/`Alt+Y` Tap, `Alt+Q`/`Alt+I` Downbeat hier); MCP: `set_beatgrid`.
* **Tempowechsel (variables Raster):** Tracks mit gespieltem Schlagzeug oder
  Tempowechsel bekommen mehrere Raster-Marker. Die Analyse findet sie selbst,
  Importe aus rekordbox/Traktor bringen ihre mit. Im GRID-Modus erscheinen die
  Marker als Fähnchen mit ihrem Tempo; *MARKER* setzt, löscht und springt
  zwischen ihnen oder vereinfacht das Raster. Alle Raster-Korrekturen wirken auf
  den Abschnitt an der Abspielposition. In der Bibliothek kennzeichnet „~“ vor
  der BPM ein variables Tempo.

  ![Variables Raster](shots/vargrid.png)
* **Beatgrid und Beatmatching:** Die Taste *GRID* an jeder Waveform blendet das
  Raster in allen Waveforms ein oder aus (in jedem Pad-Modus; im GRID-Modus ist es
  immer sichtbar). Die Waveforms laufen in Echtzeit: Decks im gleichen Tempo haben
  gleich breite Beats, synchrone Raster liegen übereinander. Neben der BPM steht die
  Abweichung zum Sync-Master (z. B. „+0.12“). Unter der Übersicht zeigt ein
  Phasenbalken, ob der Beat vorne (rechts) oder hinten (links) liegt. Doppelklick
  auf die BPM: Ziel-BPM eintippen; liegt sie außerhalb des Pitch-Bereichs, bietet
  CrateDeck ±16 % / ±50 % an. ◀◀ / ▶▶ unter dem Pitch-Fader bremsen bzw.
  beschleunigen, solange sie gedrückt sind. Shift-Ziehen stellt den Pitch-Fader
  fein ein, MIDI-Pitch-Bend-Nachrichten haben 14 Bit Auflösung.
* **Tastatur:** alle Hauptfunktionen, frei belegbar unter *Einstellungen → Tastatur*.
  Standard: Deck A `Q` Cue, `W` Play, `E` Sync, `1–8` Hot Cues; Deck B `I` Cue,
  `O` Play, `P` Sync, `Shift+1–8`; `Shift+←/→` lädt den gewählten Track,
  `Strg+F` Suche, `Strg+R` Aufnahme.
* **Sprache:** Deutsch oder Englisch unter *Ansicht → Sprache* oder oben in den
  *Einstellungen*; „Systemsprache“ folgt dem Betriebssystem (Standard).
* **MIDI:** *Einstellungen → MIDI*: Controller wählen, „Lernen“ neben einer
  Funktion klicken und den Regler bewegen. Mappings werden als TOML gespeichert
  (`<Konfig>/CrateDeck/midi/mapping.toml`) und lassen sich exportieren/laden.

### Bibliothek

![Bibliothek mit Spalten, Playlist-Ordnern, Smart Playlist und Vorschlägen](shots/library.png)

*Feldsuche, Mehrfachauswahl, zusätzliche Spalten (Farbe, Bewertung, Jahr,
Format), Playlist-Ordner mit einer Smart Playlist und die Vorschläge.*

* **Auswahl:** Klick, Shift-Klick (Bereich), Strg/Cmd-Klick (hinzufügen),
  Strg/Cmd+A. Jede Aktion im Rechtsklick-Menü wirkt auf die ganze Auswahl –
  in eine Liste ziehen, analysieren, Stems, Automix, Tags bearbeiten,
  entfernen (mit Rückfrage).
* **Spalten:** Rechtsklick auf den Tabellenkopf blendet Spalten ein und aus
  (Album, Jahr, Kommentar, Bewertung – klickbare Sterne, Gespielt, Zuletzt
  gespielt, Hinzugefügt, Format/Bitrate, LUFS, Farbe, Cover, …). Einen
  Spaltenkopf ziehen ändert die Reihenfolge; Breiten und Reihenfolge werden
  gespeichert.
* **Suchsyntax:** Freie Wörter suchen überall, Felder grenzen ein:
  `bpm:120-128`, `bpm:>=124`, `key:8A` (`key:8A~` = harmonisch passend),
  `genre:house`, `rating:>=4`, `year:2020-2024`, `added:<30d`,
  `lastplayed:>90d`, `stems:ki`, `missing:yes`, `offline:yes`, `-artist:xyz`
  schließt aus, `"deep house"` hält Leerzeichen zusammen. Das **?** neben dem
  Suchfeld zeigt alles; ein ⚠ meldet unbekannte Felder.
* **Cover** werden im Hintergrund in einen Cache gelesen und im Deck-Kopf und
  als Spalte gezeigt.
* **Fehlende Dateien** sind grau mit ⚠; der Filter *Fehlende Dateien (n)*
  zeigt sie. Rechtsklick → *Datei suchen …* oder *Ordner durchsuchen …* findet
  verschobene Dateien über Name, Länge und Größe; Cues, Listen und Verlauf
  bleiben erhalten.
* **Tags:** Rechtsklick → *Tags bearbeiten …* für einen oder viele Tracks (nur
  geänderte Felder werden geschrieben). *Tags in Dateien schreiben* (aus
  Werk aus) ändert auch die Audiodateien – sicher über eine geprüfte Kopie,
  nie bei einem Track, der auf einem Deck liegt.
* **Playlist-Ordner:** *+* neben *Playlists & Crates* legt Playlists, Crates,
  Smart Playlists und Ordner an; Ordner lassen sich verschachteln, Listen und
  Ordner per Ziehen verschieben, beim Löschen eines Ordners rückt der Inhalt
  eine Ebene hoch. rekordbox- und Traktor-Importe behalten ihre Ordner.
* **Ordneransicht:** *Ordner* in der Seitenleiste zeigt die Musikordner wie auf
  der Platte (Schalter *inkl. Unterordner*) und folgt Änderungen auf der
  Platte. Beim Import fragt CrateDeck: nur Sammlung, Sammlung und
  Ordneransicht (Standard) oder zusätzlich als Crates spiegeln. Gespiegelte
  Crates (↻) bleiben verbunden: neue Dateien kommen dazu, entfernt wird nichts
  automatisch; *Verbindung zum Ordner lösen* macht normale Crates daraus.
* **Smart Playlists (⚡):** Regeln in der Suchsyntax, „alle Regeln“ oder „eine
  Regel genügt“, Sortierung und Höchstzahl; sie aktualisieren sich selbst.
* **Duplikate:** *Datei → Duplikate finden …* gruppiert Tracks mit gleichem
  (normalisiertem) Titel und Artist und einer Länge innerhalb ±2 s (optional
  Lautheit als leichter Fingerabdruck). Den zu behaltenden Track wählen;
  Listeneinträge, Cues, Bewertung und Plays gehen auf ihn über.
* **Verlauf in Sitzungen:** Eine neue Sitzung beginnt nach 2 Stunden Pause
  oder per Rechtsklick auf *Verlauf → Neue Sitzung beginnen*. Eine Sitzung
  lässt sich als Playlist speichern oder als Text-Tracklist exportieren bzw.
  kopieren.
* **Export:** *Datei → Als rekordbox-XML exportieren …* (Tracks, Cues, Grid,
  Playlists und Ordner) sowie M3U8 für die Ansicht oder jede Liste.
* **Externe Laufwerke:** CrateDeck merkt sich das Laufwerk jedes Musikordners
  (Volume-Seriennummer / UUID). Tracks auf einem abgezogenen Laufwerk sind
  *nicht verbunden* (⏏, grau), nicht fehlend; *Nur verbundene Laufwerke*
  blendet sie aus. Kommt das Laufwerk zurück, beobachtet CrateDeck es wieder,
  gleicht seine Ordner ab („12 neue Tracks“) und setzt pausierte Analyse- und
  Stem-Aufträge fort. Ein neuer Laufwerksbuchstabe oder Mount-Punkt wird
  erkannt, und alle Pfade (Tracks, Crates, Sample-Ordner, Sampler-Banken)
  werden umgeschrieben.
* **Vorschläge:** Der Knopf *Vorschläge* zeigt Tracks, die zum laufenden Deck
  passen (gespielte Tonart und Tempo) – Doppelklick lädt auf das freie Deck.
* **Vorhören:** Leertaste oder das ▶ in einer Zeile spielt den Track **nur auf
  dem Kopfhörer** (nie auf dem Master, ohne Sync und Effekte), ab dem ersten
  Hot Cue oder etwa 30 % der Länge. Die Leiste über der Tabelle zeigt eine
  kleine Übersicht mit Phrasen und Gesang – Klick springt. Tracks auf einem
  getrennten Laufwerk geben nur einen Hinweis.
* **Phrasen:** Die Analyse teilt Tracks auf dem Beatgrid in Intro, Aufbau,
  Drop/Hauptteil, Break und Outro (Energie je 8 Takte). Die Deck-Übersicht
  zeigt sie als farbige Bänder; Automix nimmt Intro-Ende und Outro-Anfang als
  Mix-Punkte, wenn keine von Hand gesetzt sind. *Einstellungen → Bibliothek →
  Hot Cues an Phrasengrenzen* belegt nur leere Slots.
* **Gesang:** Sind Stems berechnet, findet CrateDeck die Gesangsstellen im
  Vocal-Stem und markiert sie oben in der Deck-Übersicht. Suche
  `vocals:intro` (Intro ohne Gesang), `vocals:none` (instrumental) oder
  `vocals:yes`; Tracks ohne Stems passen nie.

### HID-Controller

* Controller, die **HID** statt MIDI sprechen (Native Instruments Traktor Kontrol S2/S3/S4, Z1, F1, MX2, EKS Otus,
  Pioneer-CDJs im HID-Modus, …), laufen mit den **Mixxx-HID-Mappings** über die Mixxx-Skriptschicht – erkannt über
  Vendor/Product/Usage/Interface, Suche alle 2 s, Abziehen und Wiedereinstecken ohne Neustart, ein Thread pro Gerät
  (*Einstellungen → MIDI → HID-Controller*). Linux braucht die udev-Regeln
  (`packaging/linux/70-cratedeck-hid.rules`, im Tarball und AppImage); macOS fragt eventuell nach
  „Eingabeüberwachung“. Der Probelauf über die 18 Mixxx-HID-Mappings besteht bei 16 (zwei Mixxx-Skripte scheitern
  von selbst). Bildschirme der Geräte werden nicht unterstützt. **Nur mit synthetischen Reports getestet – kein echtes
  Gerät.** Alle HID-Mappings sind „Community, ungetestet“. Siehe `docs/hid.md`.

### Sync: MIDI Clock

* **MIDI Clock senden** (*Einstellungen → Sync*, **CLK** in der Kopfleiste): Tempo und Takt des Sync-Masters an
  Drumcomputer und Synthesizer auf beliebigen MIDI-Ausgängen – 24 Impulse pro Viertel, Start auf dem nächsten Takt,
  Stopp, optional Song Position Pointer, Latenz-Ausgleich. Die Clock folgt dem echten Master, auch in der Sandbox.
  **Ableton Link** (Taste **LINK · n**) teilt Tempo und Takt in beide Richtungen: ein Deck ohne SYNC gibt das Tempo der
  Sitzung vor, ein Deck mit SYNC folgt ihr; Beitreten kapert nie eine laufende Sitzung. Link wird aus dem Submodul
  `third_party/link` mit dem C++-Compiler gebaut, den Rust ohnehin braucht (kein CMake, kein libclang). „Ableton Link“
  ist eine Bezeichnung der Ableton AG. Details (Englisch): [docs/sync.md](docs/sync.md).

### Streaming: Netzwerk-Lautsprecher (Sonos, DLNA) und Live senden

![Einstellungen → Streaming](shots/streaming.png)

* **Einstellungen → Streaming** enthält alles zum Streaming in einem Tab: die **Netzwerk-Lautsprecher**, **Live
  senden** (Icecast / Shoutcast) und den **lokalen Stream-Server**, dazu einen Netzwerk-Monitor.
* **Netzwerk-Lautsprecher:** CrateDeck spielt den Master auf **Sonos** (auch Gruppen, Räume mit eigener Lautstärke,
  Titel in der Sonos-App) und anderen **DLNA-/UPnP-AV-Geräten**: Der Master wird als HTTP-Stream bereitgestellt, der
  Lautsprecher bekommt per UPnP den Auftrag, ihn abzuspielen. Gedacht für Automix und Partys: einige Sekunden
  Verzögerung, der Kopfhörer bleibt unverzögert, die Kopfleiste zeigt die Verzögerung. Windows fragt einmal nach der
  Firewall (die Lautsprecher holen den Ton von diesem Rechner). Die Adresse des Stream-Servers lässt sich für jeden
  anderen Player kopieren. AirPlay wurde entfernt (AirPlay 2 ist nicht geplant). **Nur gegen eine nachgebaute Sonos
  getestet – kein echter Lautsprecher.** Details (Englisch): [docs/network-speakers.md](docs/network-speakers.md).

### Live senden und Sandbox

![Auf Sendung, Sandbox an](shots/broadcast.png)

* **ON AIR** (neben REC) sendet den Master an Icecast 2 (Ogg Opus oder MP3,
  optional TLS) oder Shoutcast v1 (MP3), mit dem Titel des wirklich hörbaren
  Tracks, und verbindet sich nach Netzabbrüchen neu. Server legst du unter
  *Einstellungen → Streaming* an; Passwörter liegen nur im Schlüsselbund des
  Systems. Details (Englisch): [docs/broadcast.md](docs/broadcast.md).
* **SANDBOX** (Taste, `Strg+B`, MIDI-Ziel `sandbox`): Das Publikum hört den
  Mix unverändert weiter, während du im Kopfhörer frei probierst – springen,
  loopen, Effekte, sogar einen anderen Track laden. CUE/MST mischt Sandbox
  und echten Master, die Linie MASTER zeigt, wo das Publikum ist. Beim
  Verlassen ist alles wie vorher; Cue- und Grid-Änderungen kannst du behalten
  oder verwerfen. Braucht einen Kopfhörer-Ausgang; kostet während der Sandbox
  etwa die doppelte Rechenleistung. Automix läuft solange auf dem echten
  Master weiter (Laden, Übergänge, Titel).

### Controller

Controller einstecken – CrateDeck sucht ein Mapping über den Portnamen
(zuerst eigene, dann mitgelieferte), lädt es, setzt die LEDs und verbindet
nach dem Abziehen wieder neu, ohne Neustart. Mappings kennen eine
Shift-Ebene, Ziele, die der Seitenumschaltung folgen (A/C, B/D), Soft
Takeover, 14-Bit-Fader, Pad-Modi, farbige LEDs und Regler, die das Gerät
selbst regelt.

| Mitgeliefertes Mapping | Stand |
|---|---|
| Hercules DJControl Starlight | läuft nach dem Einstecken ohne Anlernen: alle Bedienelemente und LEDs aus der Referenz des Hercules-Supports, die Pad-Modi des Geräts werden am Bildschirm angezeigt, Sockel-Beleuchtung *Gerät / Pegel / aus*. Noch nicht am echten Gerät geprüft ([Referenz](docs/controllers/hercules-djcontrol-starlight.md)) |
| Pioneer DDJ-FLX4 | aus der offiziellen MIDI-Liste von AlphaTheta: Deck, Mixer, Jog, Pads, LEDs. **Ungeprüft, Rückmeldung erwünscht** ([Quellen](docs/controllers/herstellerquellen.md)) |

Jeder andere Controller geht über MIDI-Learn oder eine eigene Mapping-Datei;
*Einstellungen → MIDI → Monitor* zeigt, was das Gerät sendet. Format, Ziele,
LED-Zustände und wie man ein Mapping beiträgt: [docs/mappings.md](docs/mappings.md).

### Vier Decks

![Vier Decks](shots/four-decks.png)

Umschalten über *Ansicht → Anzahl Decks: 2 / 4* (oder in den *Einstellungen*).
Mit vier Decks zeigt jede Seite immer ein Deck, mit einem Umschalter darüber:
links A/C, rechts B/D, wie an einem Vier-Deck-Controller.

* **Warum ein Umschalter:** Das volle Deck mit Pads und Stems bleibt bei
  1440×900 bedienbar.
* **Derselbe Umschalter für MIDI:** Die Aktionen „Seite links: A/C umschalten“
  und „Seite rechts: B/D umschalten“ bewegen ihn. So spielt auch ein
  Zwei-Deck-Controller alle vier Decks.
* **Mixer:** zeigt C A B D. Die Tasten L / – / R legen einen Kanal auf den
  Crossfader (Standard: A und C links, B und D rechts).
* **Sync-Master:** per Rechtsklick auf SYNC wählen. Sonst ist es das laufende
  Deck, das zuerst gestartet wurde.
* **Zurück auf zwei Decks:** Alles sieht aus wie bisher, C und D werden
  pausiert.

LEDs für den Seitenumschalter lassen sich in der Mapping-Datei eintragen:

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

Automix spielt eine Liste selbstständig und mischt im Takt. Das ist praktisch
für Pausen, Hintergrundmusik, die Aufwärmphase oder wenn der DJ kurz weg muss.

* **Liste füllen:** Tracks auf *Automix* in der Bibliotheks-Seitenleiste
  ziehen, Rechtsklick auf eine Playlist → *Playlist an Automix senden* oder
  Rechtsklick auf einen Track → *Als Nächstes spielen*. Die Reihenfolge lässt
  sich per Ziehen ändern.
* **Starten:** mit der Taste AUTOMIX in der Kopfzeile oder *START* in der
  Liste. Jeder Track beginnt an seinem Mix-In auf einem Taktanfang. Am Mix-Out
  des laufenden Tracks startet der nächste synchron auf dem Takt, und der
  Übergang läuft beat-genau in der Audio-Engine. Danach kehrt das Tempo zum
  Originaltempo des neuen Tracks zurück.
* **Übergang:** EQ-Wechsel (Standard: In der Mitte geht der alte Bass raus und
  der neue rein), Crossfade oder Filter; 8, 16, 32 oder 64 Beats; wahlweise
  mit Echo-Out. Tracks, deren Tempo mehr als ±8 % auseinanderliegt, bekommen
  einen kurzen Crossfade ohne Sync.
* **Übernehmen:** Wer Fader, EQ, Filter, Crossfader oder Play/Cue eines
  Automix-Decks bedient, pausiert Automix sofort. *Fortsetzen* macht weiter.
* **Mix-Punkte:** Die Analyse findet sie und überspringt dabei Stille am Anfang
  und Ende. Du kannst sie selbst setzen, mit *MIX IN* / *MIX OUT* im
  GRID-Pad-Modus oder per Rechtsklick in die Waveform.

### Performance: Jog, Slip, Kanal-FX, EQ-Modelle, Mix Point Link

![Performance-Bedienelemente](shots/perform.png)

*Deck A im Pad-Modus FX mit SLIP und laufendem Loop (die dünne SLIP-Linie in der
Waveform zeigt, wo der Track jetzt wäre), der Mixer mit Dub Echo als Kanal-FX
und ein Mix Point Link von A nach B mit Countdown in Beats.*

* **Scratchen ohne Timecode:** Unter *Einstellungen → MIDI* pro Deck „Jog
  berühren“ (Note) und „Jog drehen“ (relativer Regler) lernen. Berührt folgt
  die Platte dem Teller, auch rückwärts und bei gestopptem Deck; losgelassen
  läuft sie wie ein Plattenspieler wieder auf Tempo an. Am Rand gedreht ist
  der Jog Pitch Bend. Die Kodierung (Zweierkomplement, 64 ± n, Vorzeichen-Bit)
  wird pro Zuordnung gewählt, Schritte und Sekunden pro Umdrehung pro Mapping
  (Standard: Schallplatte mit 33⅓ U/min, 1,8 s). Mit der Maus: große Waveform
  eines laufenden Decks gedrückt halten und ziehen (abschaltbar unter
  *Einstellungen → MIDI*); bei pausiertem Deck spult Ziehen wie bisher.
  Keylock pausiert beim Scratchen.
* **Pad-Modus FX:** *SLIP*, *REVERSE*, *CENSOR* (halten), *BRAKE*, *SPINBACK*
  und Loop-Rolls 1/16, 1/8, 1/4; die Länge von Brake/Spinback (1–4 Beats oder
  0,5–4 s) steht unter den Pads. Ein Pad-Modus lässt die Deck-Höhe gleich –
  eine zusätzliche Reihe würde bei 1440×900 die Stems aus dem Bild schieben.
* **Slip:** Solange SLIP an ist, laufen Scratch, Loop, gehaltener Hot Cue und
  Reverse im Hintergrund weiter; danach geht es dort weiter – im Takt, auch mit
  SYNC und variablem Raster. Loop-Rolls (zweite Reihe im LOOP-Pad-Modus:
  1/8 … 1, Shift halbiert) und Censor verhalten sich immer so.
* **Kanal-FX:** Die Leiste über dem Crossfader wählt, was alle Kanalregler tun:
  *Filter*, *Dub Echo* (¼ / ¾ Beat), *Space* (Hall dunkel / hell), *Noise*,
  *Gate/Crush*, *Pitch* (Wobble / Vibrato). Mitte = aus; Echo und Hall klingen
  nach dem Zurückdrehen aus.
* **EQ-Modelle** (*Einstellungen → Audio*): Isolator (voller Kill pro Band),
  klassischer DJ-Mixer-EQ (+6 … −26 dB, Kuhschwanz und Glocke) oder 2 Bänder.
  Die Kill-Tasten sind in jedem Modell ein echter Kill; Umschalten während der
  Wiedergabe knackt nicht.
* **Mix Point Link:** *LINK* neben dem Taktzähler eines laufenden Decks (oder
  das Rechtsklick-Menü seiner Waveform) startet das andere Deck auf dem Takt
  des Mix-Outs, gesynct und auf seinem Mix-In. Fader und EQ bleiben bei dir –
  Rechtsklick auf *LINK* für „Übergang wie Automix“. Beide Decks zeigen den
  Link und die Beats bis zum Start; nochmal klicken hebt ihn auf. MCP:
  `link_mix_points`.

## Stem-Trennung (DSP und KI)

* **Live (DSP):** nach dem Laden trennt jedes Deck in wenigen Sekunden Vocals, Drums,
  Bass und Melodie – ohne Modell, auf jeder Plattform.
* **KI (Demucs v4 über ONNX Runtime / `ort`):** unter *Einstellungen → Komponenten*
  ein Modell von Hugging Face herunterladen
  ([smank/htdemucs-onnx](https://huggingface.co/smank/htdemucs-onnx), MIT):
  *HTDemucs* (304 MB) oder *HTDemucs FT* (811 MB, beste Qualität). Die Dateien landen im
  Benutzer-Datenordner (`<Daten>/CrateDeck/Models`), nicht im Projekt, und werden per
  SHA-256 geprüft.
* **Vorberechnen:** Rechtsklick auf Track/Playlist → *Stems vorberechnen* oder die ganze
  Sammlung in den Einstellungen. Ergebnisse liegen verlustfrei (FLAC) in
  `<Daten>/CrateDeck/Stems` und werden beim Laden sofort verwendet; ohne gespeicherte
  Stems trennt das Deck live (DSP, optional KI).
* **Stem-Kanäle** (unter den Pads, je einer für V/D/B/M): der Buchstabe schaltet den
  Stem stumm und merkt sich die Lautstärke; der Balken stellt die Lautstärke 0–100 % ein
  (ziehen, Mausrad ±5 %, Doppelklick 100 %) – die farbige Füllung ist der eingestellte
  Wert, der dünne weiße Balken der Pegel; der kleine Drehregler ist ein Filter pro Stem
  wie der Kanalfilter (links Tiefpass, rechts Hochpass, Doppelklick aus). In schmalen
  Fenstern zeigt ein Umschalter *VOL / FILTER* eines von beiden. Die Pads *ACAPELLA*,
  *INSTR.* und *DRUMS* stellen beim zweiten Druck die vorherigen Werte wieder her. Neue
  Tracks starten mit neutralen Stem-Reglern (Einstellung *Stem-Regler beim Laden
  zurücksetzen*). MIDI-Learn: Lautstärke und Filter jedes Stems; Tastatur: „Stem …
  stumm/an“; MCP: `set_stems` mit `filter`.
* **Key Shift / Key Sync:** Pad-Modus **KEY**: −3 … +3 Halbtöne, *RESET* und *KEY
  SYNC* (kleinste Verschiebung zur Tonart des anderen Decks – harmonisch oder gleiche
  Tonart, siehe *Einstellungen → Bibliothek → Decks*; nochmal drücken setzt zurück).
  Klick auf den Tonart-Chip im Deck-Kopf öffnet −/+/Reset, das Mausrad darauf
  verschiebt um ±1. Der Chip zeigt analysierte Tonart und Verschiebung (`9A +1`); ohne
  Keylock verschiebt auch das Tempo die Tonart, angezeigt als `9A → ≈2A` („≈“ = mehr
  als 25 Cent daneben). Ab ±3 Halbtönen gelb (hörbare Artefakte möglich). Alle
  Tonart-Hinweise (Bibliothek, Filter, MCP) nutzen die gespielte Tonart. MIDI-Learn/
  Tastatur: Key −1/+1/Reset/Sync und ein Regler −6 … +6; MCP: `set_key`.
* **Sampler:** Pad-Modus **SAMPLER** in jedem Deck (Seiten *1–8* / *9–16*, *STOP*,
  Bank-Menü) oder unter *Ansicht* eine Sampler-Leiste über der Bibliothek mit allen 16
  Slots. Samples laden: Klick auf ein leeres Pad, Track aus der Bibliothek oder eine
  Audiodatei auf ein Pad ziehen, oder Rechtsklick → *Sample laden …* / *Loop aus Deck
  A/B übernehmen* (der aktive Loop wird zum Sync-Loop-Sample). Rechtsklick auf ein Pad:
  **One-Shot** (spielt einmal; erneut drücken startet neu), **Gate** (spielt, solange
  gedrückt) oder **Loop** (bis zum nächsten Druck), *Sync* (Loops werden ohne
  Tonhöhenänderung auf das Master-Tempo gestreckt), Länge in Beats (aus dem Dateinamen
  wie „4 beats“ oder „2 bars“, aus der Tempo-Analyse oder von Hand), Lautstärke, Name
  und Farbe. Ist QUANT an, starten Loops auf dem nächsten Beat des Masters (ab 4 Beats
  auf dem nächsten Takt). Der Sampler hat einen eigenen Kanal in der Effekt-Zeile
  (Lautstärke, Filter, PFL, Pegel, STOP), läuft nicht über den Crossfader, ist in der
  Aufnahme enthalten, und die FX-Einheiten lassen sich mit ihrer *S*-Taste auf ihn legen.
  Samples bis 60 s. **Bänke** (z. B. „Hochzeit“, „Club“) werden als
  `<Daten>/CrateDeck/samplers/<Name>.toml` gespeichert und *verweisen* nur auf die
  Audiodateien; fehlt eine Datei, bleibt der Slot leer und zeigt einen Hinweis.
  CrateDeck liefert keine Samples mit – eigene verwenden oder freie Klänge mit passender
  Lizenz (z. B. freesound.org mit CC0 oder die Sample-Pakete der eigenen DAW).
  MIDI/Tastatur: „Sampler 1–16“ (Note an = auslösen, Note aus = Gate loslassen), alle
  stoppen, Seite umschalten, Lautstärke und Filter; MCP: `sampler_status`,
  `sampler_trigger`, `sampler_stop`, `sampler_load` (nur Bibliotheks-Tracks).
* **Sampler-Banken, Samples, Aufnahme:** *Banken verwalten …* (Bank-Menü oder
  *Einstellungen → Sampler*) listet alle Banken mit belegten Slots: Neu, Umbenennen,
  Duplizieren, Löschen (nur die Bank-Datei, nie Audiodateien; eine Bank bleibt immer),
  Export als ZIP mit Kopien der Audiodateien und Import (Audio landet im Sample-Ordner).
  Ein Pad auf ein anderes ziehen tauscht beide, mit Strg/Cmd wird kopiert; Rechtsklick
  → *In Bank kopieren …*, *Bearbeiten …* (Start/Ende in der Waveform, Fade-in/-out,
  Verstärkung und *Normalisieren*, Beats – die Datei bleibt unverändert) und *Datei
  suchen …* für verschobene Dateien (korrigiert alle Banken). In der Seitenleiste der
  Bibliothek gibt es **Samples**: alle Audiodateien der Sample-Ordner (Standard
  `<Daten>/CrateDeck/samples`, weitere unter *Einstellungen → Sampler*, werden
  überwacht) mit Dauer, Beats/BPM, Kategorie und Verwendung in Banken; ▶ hört im
  Kopfhörer vor, eine Zeile lässt sich auf ein Pad ziehen. **REC** in der Sampler-Zeile
  nimmt ein Sample auf (Rechtsklick: Quelle Master / Deck A/B / Audio-Eingang – nicht
  während Timecode ihn nutzt –, Länge 1–16 Beats im Master-Tempo oder frei, Ziel-Slot);
  mit QUANT beginnt sie auf dem nächsten Beat und endet exakt nach den Beats. Aufnahmen
  werden als FLAC gespeichert, z. B. `Rec 2026-12-04 15-42 126bpm 8beats.flac`, und
  liegen als Sync-Loop auf dem Slot.
* **Effekt nur auf einzelne Stems:** Rechtsklick auf die A/B-Taste einer FX-Einheit
  und Stems ankreuzen, z. B. Echo nur auf den Vocals (die Taste zeigt dann `AV`). Der
  Effekt bekommt den Stem vor der Summierung, ein Echo klingt nach dem Stummschalten aus.
  Ohne fertige Stems wirkt der Effekt aufs ganze Deck.
* Test mit echtem Modell: `cargo test --release ai_stems -- --ignored --nocapture`.

## MCP-Server (KI-Assistenten)

CrateDeck enthält einen MCP-Server (Model Context Protocol). Aktivieren unter
*Einstellungen → MCP*; er lauscht nur auf `127.0.0.1` (Standard-Port 7381).

* **Claude Code:** `claude mcp add --transport http cratedeck http://127.0.0.1:7381/mcp`
* **Clients, die ein Programm starten** (z. B. Claude Desktop):
  `{"mcpServers":{"cratedeck":{"command":"<Pfad>/cratedeck(.exe)","args":["--mcp-stdio"]}}}`
  – `--mcp-stdio` leitet an die laufende App weiter.

Werkzeuge: `get_status`, `search_library`, `list_playlists`, `get_playlist`,
`load_track`, `deck_control` (play/pause/cue/sync/keylock/pfl/eject), `seek`,
`set_tempo`, `hot_cue`, `loop`, `beat_jump`, `set_channel` (Fader, Gain, EQ,
Filter), `set_master` (Crossfader, Master, Kopfhörer), `set_effect`,
`recording`, `suggest_next_tracks` (harmonisch + Tempo passend), `set_beatgrid`
(downbeat_here, nudge_ms, set_bpm, double, halve, reset, lock; `get_status` liefert
BPM, Downbeat, Sperre und Herkunft des Rasters).

Die Werkzeuge laufen auf dem GUI-Thread zwischen zwei Frames; der Audio-Thread
bleibt unberührt (Befehle wie bei Tastatur/MIDI über die lock-freie Queue).

## Architektur

```
app/                     Cargo-Workspace (Wurzel = GUI-Crate „cratedeck“)
├── src/                 GUI + Anwendungslogik (eframe/egui, wgpu)
├── crates/core-audio    Engine: Decks, Mixer, EQ, Filter, Effekte, Keylock, Recorder, cpal
├── crates/analysis      BPM/Beatgrid (Spectral Flux + Autokorrelation), Tonart (Chroma + Krumhansl), Waveforms
├── crates/library       Datenbank, Import (lofty), Suche, Playlists/Crates/Verlauf, Rekordbox/Traktor
├── crates/midi          midir, Nachrichten-Parser, Mappings, MIDI-Learn
└── vendor/webbrowser    Mini-Ersatz (siehe Windows-Hinweis)
```

**Echtzeit-Regeln im Audio-Callback** (`core-audio/src/engine.rs`):
keine Allokation (alle Puffer werden beim Start angelegt), keine Locks
(Befehle über `rtrb`-Ringpuffer, Regler als Atomics), kein I/O, kein Logging
(Zähler für Dropouts/Überlast werden als Atomics veröffentlicht und vom
GUI-Thread geloggt), kein Freigeben von Speicher (ersetzte Track-Puffer gehen
über einen zweiten Ringpuffer zurück an den GUI-Thread).

**Begründete Abweichungen vom vorgeschlagenen Stack**

| Vorschlag | Umgesetzt | Grund |
|-----------|-----------|-------|
| Dekodier-Thread füllt Ringpuffer | Loader-Thread dekodiert den ganzen Track in den RAM (`Arc<TrackBuffer>`) | Sofortige Sprünge für Hot Cues, Loops, Beat Jumps und Sync ohne Nachlade-Latenz; der Callback liest nur Speicher. So arbeiten auch die großen DJ-Programme. |
| `signalsmith-stretch` | Signalsmith Stretch (MIT) über eine eigene schlanke Bindung in `crates/stretch` (cc, ohne bindgen/LLVM), Latenz durch Vorauslesen kompensiert; eigener Pitch-Shifter als sparsamer Rückfall (Einstellung „Keylock in hoher Qualität“) | Das fertige Crate braucht libclang für bindgen; die eigene Bindung baut mit jedem C++-Compiler. |
| `rusqlite` (SQLite) | `rusqlite` mit gebündeltem SQLite (seit 0.6; vorher `redb`) + In-Memory-Index, Hintergrund-Schreiber | Echte Tabellen, die Standardwerkzeuge lesen können, Schema-Migrationen über `user_version`, konsistente Sicherungen mit `VACUUM INTO`. Suche und Sortierung laufen weiter im Speicher (50 000 Tracks laden in etwa 0,15 s). Alte `redb`-Bibliotheken werden beim Start einmalig übernommen. |
| `aubio` | eigene Analyse | Keine C-Abhängigkeit, mit synthetischen Signalen getestet. |

Weitere Details stehen als Doku-Kommentare in den Modulen (`cargo doc --open`).

## Dateien

* Bibliothek: `<Daten>/CrateDeck/library.sqlite` (SQLite, lesbar z. B. mit DB Browser for
  SQLite – nur lesen, solange CrateDeck läuft), Log: `<Daten>/CrateDeck/cratedeck.log`
  (Audio-Aussetzer werden dort als `WARN` protokolliert)
* Sicherungen der Bibliothek: `<Daten>/CrateDeck/backups/` – eine pro Tag beim Start, die
  letzten 5 bleiben; wiederherstellen unter *Einstellungen → Bibliothek → Sicherung
  wiederherstellen …* (der aktuelle Stand wird vorher selbst gesichert)
* Alte Bibliothek: Eine ältere `library.redb` wird beim Start einmalig nach SQLite übernommen
  (alle Anzahlen werden verglichen) und bleibt als `library.redb.bak` liegen. Unlesbare
  Einträge landen in der Tabelle `unreadable`. Schlägt die Übernahme fehl, arbeitet
  CrateDeck mit der alten Datei weiter, zeigt einen Hinweis und versucht es beim nächsten
  Start erneut.
* **Komplettsicherung:** *Datei → CrateDeck sichern …* schreibt ein ZIP mit Bibliothek,
  Einstellungen, MIDI-Mappings und Sampler-Banken (ohne Musik und Stems); *Datei →
  Sicherung einspielen …* stellt es wieder her (mit Bestätigung und vorheriger Sicherung
  des aktuellen Stands).
* **Export:** *Datei → Bibliothek exportieren …* schreibt JSON (alle Track-Felder, Cues,
  Grid-Marker, Mix-Punkte, Playlists, Crates, Verlauf) oder CSV (Track-Spalten), für die
  ganze Bibliothek oder die aktuelle Ansicht. Pfade stehen absolut und relativ zum
  Musikordner drin, damit ein Umzug auf einen anderen Rechner klappt. Format:
  [docs/export-format.md](docs/export-format.md) (englisch).
* Einstellungen: `<Konfig>/CrateDeck/config.toml`
* Aufnahmen: `<Musik>/CrateDeck Aufnahmen/`

`<Daten>`/`<Konfig>` sind unter Windows `%APPDATA%`, unter macOS
`~/Library/Application Support`, unter Linux `~/.local/share` bzw. `~/.config`.

## Weitere Bausteine

* **Echtzeit-Priorität:** Audio-Ausgabe, Timecode-Eingang und Ersatzausgabe laufen mit
  Echtzeit-Priorität (`audio_thread_priority`: MMCSS „Pro Audio“ unter Windows,
  Mach-Time-Constraint unter macOS, RTKit/SCHED_FIFO unter Linux).
* **Auto-Gain:** Die Hintergrund-Analyse misst die Lautheit jedes Tracks nach EBU R128
  (`ebur128`). Beim Laden setzt das Deck den Gain auf *Ziel − Lautheit* (Standard −11 LUFS,
  ±12 dB) – einstellbar unter *Einstellungen → Bibliothek*. Der Gain-Regler zeigt die
  Werte im Tooltip.
* **realfft:** BPM-, Tonart-Analyse und DSP-Stems nutzen reelle FFTs (halber Rechenaufwand).

## Lizenz

CrateDeck ist freie Software unter der **GNU General Public License v3.0 oder
neuer** (`GPL-3.0-or-later`, siehe [LICENSE](LICENSE)).

Die Bibliotheks-Crates unter `crates/` (`analysis`, `core-audio`, `library`,
`midi`, `stretch`) stehen unter **MIT OR Apache-2.0** ([LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE)), damit andere Projekte sie weiterverwenden
können; sie hängen von keinem GPL-Code ab. Die Lizenzen aller Abhängigkeiten
prüft `cargo deny` (`deny.toml`, `deny-libs.toml`) in der CI.

Mitgelieferte Fremdkomponenten (Signalsmith Stretch, ONNX Runtime, Schriftarten)
und der Hinweis zu den KI-Modellen – sie werden **nicht** mitgeliefert, sondern
bei Bedarf von Hugging Face geladen – stehen in [THIRD_PARTY.md](THIRD_PARTY.md).
