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

## HID-Mappings (Phase 4c, Teil 3)

Geräte, die kein MIDI sprechen (Traktor Kontrol, EKS Otus, CDJs im HID-Modus …), laufen über dieselbe Skriptschicht.
Dazu kamen: `*.hid.xml` lesen (`info/devices/product` mit `vendor_id`, `product_id`, `usage_page`, `usage`,
`interface_number`; auch die Form mit Attributen am `controller`), `engine.getSetting` mit den Vorgaben aus
`<settings>`, `engine.getSharedData/setSharedData`, und die HID-Schnittstelle: `incomingData(data, length)` mit einem
`Uint8Array` (die Report-ID als erstes Byte, wie bei Mixxx), `controller.send(data, length, reportID)`,
`sendOutputReport`, `sendFeatureReport`, `getInputReport`, `getFeatureReport` (Daten als Array, typisiertes Array oder
`ArrayBuffer`; gelesene Reports kommen als `ArrayBuffer`). `common-hid-packet-parser.js` liegt unverändert in
`mappings/mixxx/lib/`. Mappings, die eigene `class Deck` o. Ä. mitbringen (Traktor S4 MK3), bekommen die
gemeinsamen Mixxx-Funktionen ohne die kollidierenden Namen. **Displays** (QML-Bildschirme, Reports ab 256 Bytes) werden
verworfen.

**Probelauf über alle 18 HID-Mappings** (Mixxx `main`, Commit `b4c56cd0`, 2026-12-06; geladen, `init()`, drei
Eingangs-Reports – leer, mit Report-ID, doppelt lang –, `shutdown()`; ohne Gerät, die Reports sind Nullen):
**16 von 18 bestanden.** Nachlaufen: `CRATEDECK_MIXXX_HID_DIR=<Ordner mit *.hid.xml und Skripten> cargo test -p
mixxx-script survey_hid -- --ignored --nocapture`.

| Mapping | Skripte | Ergebnis | Reports gesendet | Display verworfen |
|---|---|---|---|---|
| Dummy Device (Screens) | 0 (nur QML) | bestanden | 0 | 1 |
| EKS Otus HID | 2 | **Fehler:** `init` wirft `out of bound` | 0 | 0 |
| Hercules DJ Console MK1 | 1 | bestanden | 16 | 0 |
| Hercules DJ Console MK2 HID | 1 | bestanden | 16 | 0 |
| Hercules DJ Console RMX HID | 1 | bestanden | 0 | 0 |
| Hercules DJ Control MP3 HID | 1 | bestanden | 34 | 0 |
| Nintendo Wii Remote | 2 | bestanden | 2 | 0 |
| Pioneer CDJ HID | 2 | bestanden | 3 | 0 |
| Sony SixxAxis | 2 | bestanden | 0 | 0 |
| Traktor Kontrol F1 | 2 | **Fehler:** `shutdown` ruft `KontrolF1.shutdownHardware`, das es nirgends gibt | 5 | 0 |
| Traktor Kontrol S2 MK3 | 2 | bestanden | 38 | 0 |
| Traktor Kontrol S2 MK1 | 2 | bestanden | 20 | 0 |
| Traktor Kontrol S2 MK2 | 2 | bestanden | 33 | 0 |
| Traktor Kontrol S3 | 2 | bestanden | 98 | 1 |
| Traktor Kontrol S4 MK2 | 2 | bestanden | 100 | 0 |
| Traktor Kontrol S4 MK3 | 1 | bestanden | 281 | 0 |
| Traktor Kontrol Z1 | 2 | bestanden | 13 | 0 |
| Traktor MX2 | 2 | bestanden | 39 | 0 |

Die beiden Fehler liegen in den Mixxx-Skripten selbst: Beim EKS Otus ist ein Ausgangs-Report (`set_trackpad_mode`) mit
`addControl` statt `addOutput` angelegt, seine Länge reicht dann nicht für das Feld (`DataView.setUint8` außerhalb);
beim F1 fehlt `shutdownHardware`. Ob Mixxx selbst dort ebenfalls stolpert, wurde nicht geprüft. Die Skripte wurden nicht
verändert. Außerdem zeigt der Probelauf nur, dass Laden, `init()` und ein Eingangs-Report laufen. Ob ein Gerät richtig
reagiert, zeigt erst ein echtes Gerät. Die Mappings der Mixxx-Version sind „Community, ungetestet“.

Die vier Hercules-HID-Mappings enthalten in Mixxx keine Geräte-IDs; CrateDeck erkennt sie nicht selbst: Das Gerät
erscheint in *Einstellungen → MIDI → HID-Controller* als „kein Mapping“, dort wird das Mapping von Hand gewählt. In der Auswahl sind sie mit „von Hand wählen“ gekennzeichnet. Öffentlich bekannt ist nur die Hersteller-ID `06f8` (Guillemot/Hercules, aus Mixxx' `res/linux/mixxx-usb-uaccess.rules`): Die udev-Regeln öffnen sie als Ganzes; Produkt-IDs wurden nicht gefunden und nicht erfunden.

**`getInputReport`:** liefert nichts, weil `hidapi` 2.6.7 (neueste Veröffentlichung) den Aufruf nicht hat; im Hauptzweig des Projekts ist er vorhanden, aber nicht veröffentlicht. Benutzt von: Traktor Kontrol S2 MK1, S3, S4 MK3, Z1 und MX2 (meist, um den Anfangszustand der Regler einmal zu lesen). Sobald eine Version ihn enthält, wird aktualisiert.

**Jog mit hohen Auflösungen:** Die S2-MK3-Skripte rechnen selbst (10-Bit-Position, 22-Bit-Zähler mit Überlauf) und
setzen die Steuerungen `scratch2_enable`, `scratch2` (Geschwindigkeit) und `jog`; `scratch2_enable`/`scratch2` laufen
jetzt über den Jog-Pfad (1 Schritt = 3 ms Audio; die Geschwindigkeit wird einmal je Millisekunde in ganze Schritte
umgerechnet und gebündelt, höchstens ein Aufruf je Millisekunde). Getestet mit synthetischen Reports (Zähler mit
Überlauf, vorwärts/rückwärts, 2,4-fache und sehr schnelle Drehung): gleichmäßig innerhalb ±30 % je 20 ms,
Mittelwert ±1 Schritt (`bridge::hid_tests`). `jog` (Pitch-Bend) läuft wie bisher über die Zuordnungstabelle.

## Getestete Geräte

| Gerät | Abdeckung | getestet von | Stand |
|---|---|---|---|
| Hercules DJControl Starlight (Mixxx-Mapping) | Probelauf bestanden, Gegenprobe gegen das native Mapping | – | nicht am Gerät |
| Pioneer DDJ-FLX4 (Mixxx-Mapping) | Probelauf bestanden, Gegenprobe, Keep-alive-SysEx aus dem Zeitgeber | – | nicht am Gerät |
| Numark Mixtrack Pro FX (Mixxx-Mapping) | Probelauf bestanden | – | nicht am Gerät |

Wer ein Mixxx-Mapping mit echtem Gerät ausprobiert: bitte das Ergebnis über die Issue-Vorlage
„Controller mapping“ melden; es kommt in diese Tabelle.
