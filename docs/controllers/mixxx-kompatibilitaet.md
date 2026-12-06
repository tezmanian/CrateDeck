# Mixxx-Mappings in CrateDeck – Kompatibilität

Stand der Umsetzung (Phase 4b): **XML-Teil, Abdeckungsbericht, Import, Export, Skript-Engine mit Probelauf**.
Die Skripte laufen im Probelauf (Import-Fenster, Tests); sie sind **noch nicht** an die Steuerung von CrateDeck angeschlossen.
Deshalb zählt die Abdeckung Skript-Einträge nicht als unterstützt, bis die Skriptschicht aktiv ist
(`Coverage::percent_supported`).

| Teil | Stand |
|---|---|
| `*.midi.xml` lesen (`MixxxControllerPreset` und `MixxxMIDIPreset`) | fertig |
| Optionen `normal`, `invert`, `button`, `switch`, `rot64`, `rot64inv`, `rot64fast`, `diff`, `selectknob`, `spread64`, `herc-jog`, `soft-takeover`, `fourteen-bit-msb/-lsb` | fertig (`rot64fast`/`spread64` wie `rot64`, ungenau) |
| Übersetzungstabelle Mixxx → CrateDeck, in beide Richtungen getestet | fertig |
| Abdeckungsbericht: ehrliche Zahlen (nativ / brauchen Skriptschicht / ohne Gegenstück) | fertig |
| Import (Einstellungen → MIDI) mit Abdeckung **und Probelauf der Skripte**, Ablage unter `midi/mixxx/<Name>/` | fertig; Vorrang: eigene, mitgelieferte native, importierte |
| Export als Mixxx-XML mit Verlustliste und GPL-Hinweis | einfache Zuordnungen und LEDs; **kein** erzeugtes Skript |
| QuickJS-Engine `crates/mixxx-script`: Zeitgrenze (20 ms, Laden/`init` 3 s), Speichergrenze, kein Dateisystem/Netz | fertig |
| Schnittstelle: `getValue/setValue/getParameter/setParameter/getDefaultValue/reset`, `makeConnection`/`makeUnbufferedConnection`/`connectControl`/`trigger` (Rückruf bei Änderung, ≤ 60 Hz je Steuerung), `softTakeover*`, `scratchEnable/Tick/Disable`, `isScratching`, `brake/spinback/softStart`, `beginTimer/stopTimer`, `include`, `midi.sendShortMsg/sendSysexMsg`, `ColorMapper` | Engine fertig und getestet; die **Host-Seite** für CrateDeck (Scratch, Soft Takeover, Werte aus dem `publish()`-Snapshot, Skript-Thread, LED-Ausgabe) ist **offen** |
| Mixxx-Bibliotheken `common-controller-scripts.js`, `midi-components-0.0.js`, `lodash.mixxx.js` unverändert in `mappings/mixxx/lib/` | fertig |
| Gegenprobe nativ gegen Mixxx-Skript (Starlight, FLX4) über die Skriptschicht | **offen** (braucht die Host-Seite) |
| „Mappings aus Mixxx laden …“ (Release von GitHub, Prüfsumme) | **offen** |
| Export mit erzeugtem Skript (Shift, Seiten, Farb-LEDs, Jog, rohe Nachrichten) | **offen** |

## Probelauf über alle Mixxx-MIDI-Mappings

`cargo test -p mixxx-script survey -- --ignored --nocapture` mit `CRATEDECK_MIXXX_DIR` und
`CRATEDECK_MIXXX_SCRIPTS` (Mixxx `main`, `res/controllers`, 2026-12-06, Commit `b4c56cd`):

* alle **144** XML-Dateien lassen sich lesen (19 613 Einträge: 3 847 nativ übersetzt, 11 593 hängen an Skripten);
* **116 von 144 (80,6 %)** laufen ohne Skriptfehler durch den Probelauf (Skripte laden, `init()`,
  jede `script-binding`-Funktion einmal, Zeitgeber, `shutdown()`).

Die 28 übrigen scheitern an: Skripten, die Mixxx-Objekte erwarten, die noch fehlen (z. B. `this`-Bindung
von Rückrufen als Zeichenkette, `engine.trigger` auf noch nicht aufgebaute Komponenten), einzelnen
Skript-Handlern, die nur mit echten Zuständen laufen, und drei Skripten, die länger als die Zeitgrenze brauchen
(Vestax Spin, Hercules DJ Console Mk2, Reloop Beatpad). Ein Fehler beendet nie CrateDeck.

**Am häufigsten fehlende Mixxx-Steuerungen** (Anzahl der Mappings, die sie verwenden):
`[App] num_samplers` (37), `[Channel] playposition` (35), `rateRange` (29), `beatsync` (28), `vu_meter` (28),
`quantize` (26), `reloop_exit` (25), `[Playlist] SelectTrackKnob` (25), Effekt-Rack-`group_[ChannelN]_enable`
und `[EffectRack1_EffectUnitN_EffectM] enabled` (21–24), `loop_start_position`/`loop_end_position` (21).
Das ist die Liste dessen, was als Nächstes in der Host-Seite nachgebaut werden sollte.
Als nicht nachgebaute `engine.*`-Funktion ist im ganzen Satz keine aufgefallen.

## Getestete Geräte

| Gerät | Abdeckung | getestet von | Stand |
|---|---|---|---|
| Hercules DJControl Starlight (Mixxx-Mapping) | XML + Probelauf bestanden | – | nicht am Gerät |
| Pioneer DDJ-FLX4 (Mixxx-Mapping) | XML + Probelauf bestanden, Keep-alive-SysEx kommt aus dem Zeitgeber | – | nicht am Gerät |
| Numark Mixtrack Pro FX (Mixxx-Mapping) | XML + Probelauf bestanden | – | nicht am Gerät |

Wer ein Mixxx-Mapping mit echtem Gerät ausprobiert: bitte das Ergebnis über die Issue-Vorlage
„Controller mapping“ melden; es kommt in diese Tabelle.
