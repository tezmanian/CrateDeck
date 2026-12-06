# Mixxx-Mappings in CrateDeck – Kompatibilität

Stand der Umsetzung (Phase 4b, erster Teil): **XML-Teil, Abdeckungsbericht, Import, Export und die
Grundlage der Skript-Schicht**. Die Skript-Schicht ist noch **nicht** an CrateDeck angeschlossen.

| Teil | Stand |
|---|---|
| `*.midi.xml` lesen (`MixxxControllerPreset` und `MixxxMIDIPreset`) | fertig |
| Optionen `normal`, `invert`, `button`, `switch`, `rot64`, `rot64inv`, `rot64fast`, `diff`, `selectknob`, `spread64`, `herc-jog`, `soft-takeover`, `fourteen-bit-msb/-lsb` | fertig (`rot64fast`/`spread64` wie `rot64`, ungenau) |
| Übersetzungstabelle Mixxx → CrateDeck (Decks, EQ, Filter, Master, Sampler, FX-Einheit, Bibliothek, LEDs) | fertig, getestet in beide Richtungen |
| Abdeckungsbericht („x % unterstützt – n fehlen: …“) vor dem Übernehmen | fertig |
| Import (Einstellungen → MIDI), Ablage unter `midi/mixxx/<Name>/` mit XML und Skripten | fertig; Vorrang: eigene, mitgelieferte native, dann importierte |
| Export als Mixxx-XML mit Verlustliste und GPL-Hinweis | fertig für einfache Zuordnungen und LEDs; **kein** erzeugtes Skript (Shift, Seiten, Farb-LEDs, Jog, rohe Nachrichten fallen weg und werden vorher aufgelistet) |
| QuickJS-Engine (`crates/mixxx-script`) mit Zeit- und Speichergrenze, ohne Dateisystem/Netz, `engine.getValue/setValue/beginTimer/stopTimer/log`, `midi.sendShortMsg/sendSysexMsg`, klare Fehler für Fehlendes | Grundlage fertig, **nicht angeschlossen** |
| Scratch, `makeConnection`, Soft Takeover der Engine, Zustandsrückmeldung an Skripte, Mixxx-Bibliotheken (`common-controller-scripts.js`, Components JS, lodash), Gegenprobe Starlight/FLX4 nativ gegen Mixxx-Skript | **offen** |
| „Mappings aus Mixxx laden …“ (Release von GitHub, Prüfsumme) | **offen** |

## Abdeckung der Mixxx-Mappings (XML-Teil)

Gemessen an den 144 MIDI-Mappings in `res/controllers` (Mixxx `main`, 2026-12-06):
alle 144 lassen sich lesen (`mixxx::tests::survey`, mit `CRATEDECK_MIXXX_DIR`). Von 19 613 Einträgen (Controls und LEDs)
werden 3 847 nativ übersetzt und 11 593 hängen an Skripten; der Rest hat in CrateDeck kein Gegenstück.
Das Skript-Verhalten ist erst mit der Skript-Schicht prüfbar.

## Getestete Geräte

| Gerät | Abdeckung | getestet von | Stand |
|---|---|---|---|
| Hercules DJControl Starlight (Mixxx-Mapping) | nur Testdaten, XML-Teil | – | nicht am Gerät |
| Pioneer DDJ-FLX4 (Mixxx-Mapping) | nur Testdaten, XML-Teil | – | nicht am Gerät |
| Numark Mixtrack Pro FX (Mixxx-Mapping) | nur Testdaten, XML-Teil | – | nicht am Gerät |

Wer ein Mixxx-Mapping mit echtem Gerät ausprobiert: bitte das Ergebnis über die Issue-Vorlage
„Controller mapping“ melden; es kommt in diese Tabelle.
