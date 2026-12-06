# Mixxx-Mappings in CrateDeck – Kompatibilität

Stand der Umsetzung (Phase 4b): **XML-Teil, Abdeckungsbericht, Import, Export, Skript-Engine, Host-Seite und Gegenprobe**.
Ein importiertes Mixxx-Mapping mit Skripten läuft beim Verbinden des Controllers auf einem eigenen Skript-Thread;
native Zuordnungen laufen weiter über den Router. Die Abdeckung zählt Skript-Einträge als unterstützt, wenn der
Probelauf fehlerfrei war **und** alle vom Skript genutzten Steuerungen übersetzt sind (`Coverage::apply_probe`).

| Teil | Stand |
|---|---|
| `*.midi.xml` lesen (`MixxxControllerPreset` und `MixxxMIDIPreset`) | fertig |
| Optionen `normal`, `invert`, `button`, `switch`, `rot64`, `rot64inv`, `rot64fast`, `diff`, `selectknob`, `spread64`, `herc-jog`, `soft-takeover`, `fourteen-bit-msb/-lsb` | fertig (`rot64fast`/`spread64` wie `rot64`, ungenau) |
| Übersetzungstabelle Mixxx → CrateDeck, in beide Richtungen getestet | fertig |
| Abdeckungsbericht mit ehrlichen Zahlen (nativ / Skript / ohne Gegenstück) | fertig |
| Import (Einstellungen → MIDI) mit Abdeckung und Probelauf der Skripte, Ablage unter `midi/mixxx/<Name>/` | fertig; Vorrang: eigene, mitgelieferte native, importierte |
| QuickJS-Engine `crates/mixxx-script`: Zeitgrenze, Speichergrenze, kein Dateisystem/Netz; Schnittstelle (Werte, Verbindungen, Soft Takeover, Scratch, Brake/Spinback, Zeitgeber, include, `midi.send*`, ColorMapper) | fertig |
| Mixxx-Bibliotheken `common-controller-scripts.js`, `midi-components-0.0.js`, `lodash.mixxx.js` unverändert in `mappings/mixxx/lib/` | fertig |
| Host-Seite (`crates/mixxx-script/src/bridge.rs`, `src/mixxx_host.rs`): Skript-Thread pro Mapping, `init()` beim Verbinden, `shutdown()` beim Trennen und Beenden, Lesen aus dem `publish()`-Snapshot in Mixxx-Wertebereichen, Schreiben über dieselben Ziele wie die nativen MIDI-Zuordnungen, Scratch auf den Jog-Pfad, Soft Takeover (Takeover-Logik des Routers), Brake/Spinback, LEDs der XML-`outputs` nur bei Änderung und höchstens 30 Hz, Anhalten nach drei Fehlern in Folge (Statuszeile, Einstellungen) | fertig |
| Gegenprobe nativ gegen Mixxx-Skript für Starlight und DDJ-FLX4, Keep-alive-SysEx regelmäßig aus dem Zeitgeber | fertig, Unterschiede einzeln benannt (unten) |
| „Mappings aus Mixxx laden …“: Version wählen, Download erst nach Bestätigung, nur `res/controllers` entpacken (Pfadprüfung, nichts außerhalb des Zielordners), Liste mit Abdeckung aus dem Probelauf, Auswahl übernehmen, Version und Prüfsummen merken, „nur neue und geänderte“ | fertig; Entpacken und Vergleich sind getestet, der Download selbst wurde nicht gegen GitHub ausprobiert |
| Export mit erzeugtem, kommentiertem Skript: Shift-Ebene, Jog (Scratch/Bend), Blink- und Pegel-LEDs, `on_connect`/`on_disconnect`/`keep_alive`; Starlight exportiert und neu importiert ergibt dieselben Aktionen wie das native Mapping (Unterschiede einzeln im Test benannt) | fertig; Seitenumschaltung und Farb-LEDs werden nicht exportiert, sondern vorher aufgelistet |

## Gegenprobe: erlaubte Unterschiede

Die Aufnahmen `tests/midi/starlight-reference.rec` und `tests/midi/ddj-flx4-reference.rec` (aus der Referenz-CSV)
laufen durch das native Mapping und durch das Mixxx-Mapping (XML-Einträge plus Skript über die Host-Seite).

Beide Seiten werden vor dem Vergleich auf die ausgeführte Aktion abgebildet (ein Pad heißt „Hot Cue 1 von Deck A“,
„Loop 4 Beats“, „Sampler-Slot 5“, egal ob `pad_1` im Hot-Cue-Modus oder `hotcue1`).

**Starlight:** 36 von 46 Nachrichten sind gleich, darunter Play, Cue, Sync, PFL, Pitch (14-Bit), Jog (Scratch,
Ticks, Bend), Lautstärke, Filter, Bass, Shift + Play/Cue/Sync, **Hot-Cue-Pads, Hot Cue löschen (Shift + Pad), Loop-Pads
(`beatloop_1/2/4/8`) und Sampler-Pads**; gleiche LED-Bytes für Play, Cue, Sync, PFL. Die 10 verbleibenden Unterschiede:
- Shift lässt die Cue/Master-LEDs im Mixxx-Skript leuchten (4 Nachrichten): die Mixxx-Lösung hat dort Lichter, das
  native Mapping nicht.
- Shift + Jog: Mixxx scratcht schneller, das native Mapping spult (`jog_seek`).
- Shift + Bass: Mixxx hat für Shift + Filter und Shift + Bass nur eine Steuerung (`super1` = Wet), das native Mapping
  trennt Wet und Parameter.
- FX-Pads (4 Nachrichten): das native Mapping nutzt die Performance-Pads von CrateDeck (Slip, Reverse, Censor, Brake),
  das Mixxx-Mapping schaltet Effekt 1–3 der Einheit und wählt Effekte.

**DDJ-FLX4:** 50 von 56 Nachrichten gleich. Shift + Play ist hier wie in Mixxx ein Reverse-Roll (`censor`), 4 BEAT/EXIT
wie in Mixxx `reloop`; beides war im ersten Entwurf des nativen Mappings anders (Stutter, Auto-Loop) und wurde nach
dem am Gerät getesteten Mixxx-Mapping korrigiert. Die 6 verbleibenden Unterschiede:
- BEAT SYNC (2): das Skript setzt den Zustand mit einem Druck, wenn die Nachricht kommt.
- Sampler-Pad (2): das Skript spielt nur einen geladenen Sampler; im Test ist keiner geladen.
- Shift + Jog (2): das native Mapping spult, das Skript biegt, solange das Rad nicht berührt wird.

## Probelauf über alle Mixxx-MIDI-Mappings

`cargo test -p mixxx-script survey -- --ignored --nocapture` mit `CRATEDECK_MIXXX_DIR` und
`CRATEDECK_MIXXX_SCRIPTS` (Mixxx `main`, `res/controllers`, 2026-12-06, Commit `b4c56cd`):

* alle **144** XML-Dateien lassen sich lesen (19 613 Einträge: 3 847 nativ übersetzt, 11 593 hängen an Skripten);
* **116 von 144 (80,6 %)** laufen ohne Skriptfehler durch den Probelauf (Skripte laden, `init()`, jede
  `script-binding`-Funktion einmal, Zeitgeber, `shutdown()`);
* bei **32 dieser 116** sind außerdem alle vom Skript genutzten Steuerungen bekannt – nur diese zählen in der
  Abdeckung vollständig als unterstützt.

Die 28 übrigen scheitern an Skripten, die Mixxx-Objekte erwarten, die noch fehlen, an einzelnen Handlern, die nur mit
echten Zuständen laufen, und an drei Skripten, die länger als die Zeitgrenze brauchen (Vestax Spin, Hercules DJ
Console Mk2, Reloop Beatpad). Ein Fehler beendet nie CrateDeck.

**Am häufigsten fehlende Steuerungen** (Mappings, die sie nutzen): Kanal-Kill-Tasten (`filterLow/Mid/HighKill`, 14–16), `flanger`, `fwd`/`back` (Vorspulen, 15–16), `[EffectRack1_EffectUnitN] focused_effect`/`show_focus` (14–16), `[Main] vu_meter_left/right` (14), `[SamplerN] LoadSelectedTrack` (13–14), `rate_dir` (14), `track_samples` (13), `[App] num_decks` (12).
Nachgerüstet wurden zuletzt `hotcue_X_clear`, `beatloop_N_toggle/activate/enabled` (alle Größen von 1/32 bis 64), `beatlooproll_N_activate`, die FX-Zuordnung `group_[ChannelM]_enable`, die Effekt-Plätze `…_EffectK enabled`/`effect_selector`/`meta`, `SelectPrev/NextPlaylist`, `beat_active`, `bpm`/`file_bpm`, Loop-Positionen in Samples, `reverseroll`, `start_stop`, `beatloop_activate`. CrateDeck hat je FX-Einheit einen Effekt: Platz 1 = Echo, Platz 2 = Hall, Platz 3 = Flanger (Schalter wählt den Effekt und schaltet ein, nochmal aus). `ToggleSelectedSidebarItem` hat kein Gegenstück (Auf-/Zuklappen der Seitenleiste ist reine Oberfläche).
Vorher:  27 von 116; die früheren Lücken (Effekt-Racks, `beatloop_N_enabled`, `beat_active`, `SelectPrevPlaylist`) sind geschlossen, es blieben die Steuerungen oben.
Als nicht nachgebaute `engine.*`-Funktion ist im ganzen Satz keine aufgefallen.

## Getestete Geräte

| Gerät | Abdeckung | getestet von | Stand |
|---|---|---|---|
| Hercules DJControl Starlight (Mixxx-Mapping) | Probelauf bestanden, Gegenprobe gegen das native Mapping | – | nicht am Gerät |
| Pioneer DDJ-FLX4 (Mixxx-Mapping) | Probelauf bestanden, Gegenprobe, Keep-alive-SysEx aus dem Zeitgeber | – | nicht am Gerät |
| Numark Mixtrack Pro FX (Mixxx-Mapping) | Probelauf bestanden | – | nicht am Gerät |

Wer ein Mixxx-Mapping mit echtem Gerät ausprobiert: bitte das Ergebnis über die Issue-Vorlage
„Controller mapping“ melden; es kommt in diese Tabelle.
