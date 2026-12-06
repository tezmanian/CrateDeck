# Controller-Mappings – Quellen der Hersteller

Stand: 5. Dezember 2026. Diese Recherche ist die Grundlage für die mitgelieferten Mappings in Phase 4a/4b.

**Grundregel:** Übernommen werden nur MIDI-Nachrichten (Kanal, Note/CC, Wertebereich). Das sind Fakten. Code, Dateien und Texte anderer Programme werden nicht übernommen. Jede Quelle kommt mit Herkunftsvermerk unter `source` ins Mapping.

## Was die Hersteller veröffentlichen

| Hersteller | Offizielle MIDI-Belegung | Weitere offizielle Quellen | Für CrateDeck |
|---|---|---|---|
| **AlphaTheta / Pioneer DJ** | **Ja.** „List of MIDI messages“ als PDF für viele Geräte: Spalten Kanal, Note/CC, Nummer, Status, MIDI-Out (LED), Hinweise zu Shift und 14-Bit. Gefunden u. a. für DDJ-FLX4, DDJ-RX, DDJ-SB, DDJ-SB3, DDJ-SR, XDJ-RR, XDJ-RX3, XDJ-AZ, Opus Quad. Das Handbuch des DDJ-FLX4 verweist ausdrücklich darauf. | Hardware-Diagramme je Software (rekordbox, djay, Serato) | Beste Quelle. Mappings direkt aus der Liste bauen. |
| **Hercules (Guillemot)** | **Nein** (für Starlight, Inpulse nicht gefunden). | Support-Seite → „MIDI Mapping“: fertige Mappings für Traktor, djay, DEX 3, DJUCED. Die **Mixxx-Mappings** für Starlight, MIX, Jogvision, Inpulse 200 und 300 stammen laut Datei von „DJ Phatso for Hercules Technical Support“, also vom Hersteller-Support. | Mixxx-Mapping des Hercules-Supports als Hauptquelle, Mappings für andere Software zum Abgleich. |
| **Reloop** | **Teilweise.** MIDI-Map-PDFs für manche Geräte (z. B. Mixtour, ältere Player wie RMP-3 im Handbuch), für neuere oft nicht (z. B. Mixtour Pro laut Nutzern nicht veröffentlicht). | Mappings für Traktor über Native Instruments | Je Gerät prüfen, sonst Mixxx-Mapping plus MIDI-Monitor. |
| **Numark (inMusic)** | **Nicht gefunden.** | Serato-Kurzanleitungen (nur Funktionen, keine Nummern) | Mixxx-Mapping (Community) plus MIDI-Monitor. |
| **Denon DJ (inMusic)** | **Nicht gefunden.** | Offizielle Traktor-Mappings (TSI) zum Download, z. B. MC7000 | Mixxx-Mapping plus MIDI-Monitor. |
| **Roland** | **Ja.** „MIDI Implementation Chart“ z. B. für DJ-707M | – | Liste nutzen, wenn ein Roland-Gerät dran ist. |
| **Native Instruments** | Kontrol-S-Serie arbeitet überwiegend mit **HID**, nicht MIDI. | Controller Editor | Phase 4c (HID), nicht 4a. |

## Reihenfolge für mitgelieferte Mappings

**Stufe 1 – getestet** (Gerät vorhanden):
1. **Hercules DJControl Starlight.** Referenz in `hercules-djcontrol-starlight.md`, Quelle ist das Mixxx-Mapping des Hercules-Supports. Am Gerät prüfen.

**Stufe 2 – aus offizieller Liste, „ungeprüft“ markiert** (Gerät nicht vorhanden, Nummern vom Hersteller):

2. **Pioneer DDJ-FLX4.** Das meistverkaufte Einstiegsgerät. Offizielle Liste: <https://downloads.support.alphatheta.com/software_info/dj-controllers/DDJ-FLX4/DDJ-FLX4_MIDI_message_List_E1.pdf>. Zum Abgleich: Mixxx `Pioneer-DDJ-FLX4.midi.xml`.
   **Kanäle der Performance-Pads:** Deck 1 Kanal 8 (`0x97`), mit Shift Kanal 9 (`0x98`); Deck 2 Kanal 10 (`0x99`), mit Shift Kanal 11 (`0x9A`). Die LED-Ausgänge liegen auf den normalen Kanälen 8 und 10. Quellen: Mixxx-Mapping (Zeilen beschriftet, am Gerät getestet), ein Auszug der AlphaTheta-Liste und die Zeilenfolge im PDF (Deck-1-Block vor Deck-2-Block, Shift direkt nach dem normalen Kanal, wie bei den Modus-Tasten). Übrige Kanäle: Deck 1 und 2 = Kanal 1 und 2, Effekte 5/6, Mixer und Browser 7.
3. **Pioneer DDJ-400.** Vorgänger, sehr verbreitet. Offizielle Liste auf pioneerdj.com suchen (Muster wie oben); Mixxx-Mapping zum Abgleich.

**Stufe 3 – über die Mixxx-Schicht (4b)**, Nutzer melden Ergebnisse:

4. Hercules Inpulse 200, 300 (vom Hercules-Support), 500
5. Numark Mixtrack Pro FX, Mixtrack Platinum FX
6. Reloop-Geräte mit Mixxx-Mapping (Beatmix, Mixage, Terminal Mix …)

**Warum Stufe 2 nur zwei Geräte hat:** Ein ungetestetes Mapping, das falsch reagiert, schadet dem Ruf mehr als ein fehlendes. Bei Pioneer ist die Liste vom Hersteller und vollständig. Deshalb ist das Risiko dort klein. Alles andere läuft über Mixxx und die Rückmeldung der Nutzer.

## Was die Recherche für das Mapping-Format bedeutet

Am Starlight und an der Pioneer-Liste sieht man drei Muster, die das Format aus `PROMPT-Controller-Mappings.md` abdecken muss:

1. **Shift im Gerät:** Das Gerät sendet mit Shift auf einem anderen Kanal bzw. einer anderen Note. Starlight: Kanal 2/3 → 5/6. Pioneer: eigene Noten mit „+SHIFT“. Dann ist kein Shift-Zustand in CrateDeck nötig, die Shift-Variante ist einfach ein eigenes Binding. Die Shift-Ebene in CrateDeck bleibt für Geräte, die Shift nur als eigene Taste melden.
2. **Pad-Modi im Gerät:** Die Pads senden je nach am Gerät gewähltem Modus andere Noten. Starlight: Bereiche 0x00/0x10/0x20/0x30 auf Kanal 7/8. Pioneer: eigene Kanäle für Pads und Pads + Shift. CrateDeck soll daraus den aktiven Modus erkennen und den Pad-Modus der Oberfläche mitschalten. Ziel `sideN.pad_mode_follow` bzw. Bindings mit festem Modus.
3. **14-Bit-Regler:** MSB/LSB im Abstand 32 (Starlight Pitch CC 8/40; Pioneer viele Fader und EQs). Pioneer-Jog: Werte um 0x40 (0x41 aufwärts im Uhrzeigersinn, 0x3F abwärts dagegen). Starlight-Jog: 0x01/0x7F. Beides sind vorhandene Kodierungen in CrateDeck.

Dazu kommen rohe Nachrichten, die das Mapping selbst senden muss:
- `on_connect`: Liste roher Nachrichten, die beim Verbinden gesendet werden. Beispiel Starlight: „Werte abfragen“ `B0 7F 7F`.
- `on_disconnect`: dasselbe beim Trennen. Beispiel Starlight: die Lichtshow des Geräts wieder einschalten.
- `keep_alive` mit Intervall, auch als **SysEx**. Das Mixxx-Mapping des DDJ-FLX4 sendet regelmäßig eine SysEx-Nachricht als „Keep alive“; laut Kommentar ist sie per Wireshark ermittelt. Sie steht nicht in der offiziellen Liste und ist deshalb als „ungeprüft“ zu übernehmen.
