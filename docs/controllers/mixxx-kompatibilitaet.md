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

**Starlight:** gleiche Aktionen bei Play, Cue, Sync, PFL, Pitch (14-Bit), Jog (Scratch an/aus, Ticks, Bend),
Lautstärke, Filter, Bass, Shift + Play/Cue/Sync (Stutter, zum Anfang, Sync-Master); gleiche LED-Bytes für Play, Cue,
Sync, PFL. Unterschiede: Shift lässt die Cue/Master-LEDs im Skript leuchten; Shift + Jog scratcht schneller (Mixxx)
statt `jog_seek`; Shift + Bass ist `super1` = Wet (Mixxx hat nur eine Steuerung); Hot-Cue- und Sampler-Pads heißen
anders (`hotcue1` statt `pad_1`, `sampler.slot5` statt `pad_5`); Loop-, FX- und Shift-Pads fehlen in der Übersetzung
(`beatloop_N_toggle`, Effekt-Schalter, `hotcue_X_clear`).

**DDJ-FLX4:** 40 von 56 Nachrichten gleich. Unterschiede: BEAT SYNC (das Skript setzt den Zustand mit einem Druck),
Pads (`hotcue1` statt `pad_1`; Sampler braucht einen geladenen Sampler), 4 BEAT/EXIT (das Skript verlässt eine
Schleife), Shift + Play/Cue wirken im Skript nur bei gehaltenem Skript-Shift, Shift + Jog biegt statt zu spulen.

## Probelauf über alle Mixxx-MIDI-Mappings

`cargo test -p mixxx-script survey -- --ignored --nocapture` mit `CRATEDECK_MIXXX_DIR` und
`CRATEDECK_MIXXX_SCRIPTS` (Mixxx `main`, `res/controllers`, 2026-12-06, Commit `b4c56cd`):

* alle **144** XML-Dateien lassen sich lesen (19 613 Einträge: 3 847 nativ übersetzt, 11 593 hängen an Skripten);
* **116 von 144 (80,6 %)** laufen ohne Skriptfehler durch den Probelauf (Skripte laden, `init()`, jede
  `script-binding`-Funktion einmal, Zeitgeber, `shutdown()`);
* bei **27 dieser 116** sind außerdem alle vom Skript genutzten Steuerungen bekannt – nur diese zählen in der
  Abdeckung vollständig als unterstützt.

Die 28 übrigen scheitern an Skripten, die Mixxx-Objekte erwarten, die noch fehlen, an einzelnen Handlern, die nur mit
echten Zuständen laufen, und an drei Skripten, die länger als die Zeitgrenze brauchen (Vestax Spin, Hercules DJ
Console Mk2, Reloop Beatpad). Ein Fehler beendet nie CrateDeck.

**Am häufigsten fehlende Steuerungen** (Mappings, die sie nutzen): Effekt-Racks (`group_[ChannelN]_enable`,
`…_EffectM enabled`, 18–24), `beatloop_N_enabled` (18–21), `beat_active` (20), `[Playlist] SelectPrevPlaylist` (19).
Nachgerüstet wurden `reloop_exit`, `beatsync`, `SelectTrackKnob`, `SelectNext/PrevTrack` und die lesbaren Zustände
`playposition`, `rateRange`, `vu_meter`/`VuMeter`, `quantize`, `num_samplers`, Sampler-`track_loaded`.
Als nicht nachgebaute `engine.*`-Funktion ist im ganzen Satz keine aufgefallen.

## Getestete Geräte

| Gerät | Abdeckung | getestet von | Stand |
|---|---|---|---|
| Hercules DJControl Starlight (Mixxx-Mapping) | Probelauf bestanden, Gegenprobe gegen das native Mapping | – | nicht am Gerät |
| Pioneer DDJ-FLX4 (Mixxx-Mapping) | Probelauf bestanden, Gegenprobe, Keep-alive-SysEx aus dem Zeitgeber | – | nicht am Gerät |
| Numark Mixtrack Pro FX (Mixxx-Mapping) | Probelauf bestanden | – | nicht am Gerät |

Wer ein Mixxx-Mapping mit echtem Gerät ausprobiert: bitte das Ergebnis über die Issue-Vorlage
„Controller mapping“ melden; es kommt in diese Tabelle.
