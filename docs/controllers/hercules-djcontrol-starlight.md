# Hercules DJControl Starlight – MIDI-Referenz für CrateDeck

**Status:** Vorlage für den Bau, **am Gerät zu prüfen**. Jede Zeile wird mit dem MIDI-Monitor von CrateDeck gegengeprüft und dann in `mappings/hercules-djcontrol-starlight.toml` übernommen.

**Quellen**
- Mixxx-Mapping `Hercules DJControl Starlight.midi.xml` und `Hercules-DJControl-Starlight-scripts.js` (Mixxx-Repository, `res/controllers`, GPL-2.0-or-later). Autor laut Datei: „DJ Phatso for Hercules Technical Support, contributions by Kerrick Staley“. Es stammt also vom Support des Herstellers und ist die beste verfügbare Quelle.
- Hercules selbst veröffentlicht für den Starlight keine MIDI-Nachrichtenliste, nur fertige Mappings für andere Programme (Traktor, djay, DEX 3, DJUCED; Support-Seite → „MIDI Mapping“). Diese können zum Abgleich der Nummern dienen.
- Übernommen werden nur die **Nachrichten** (Fakten). Code wird nicht übernommen. Der Herkunftsvermerk steht im Mapping unter `source`.

## Wichtige Eigenheiten

1. **Shift macht das Gerät selbst.** Mit gedrückter Shift-Taste senden die Deck-Tasten auf anderen Kanälen: Deck A Kanal 2 → **Kanal 5**, Deck B Kanal 3 → **Kanal 6**. Pads nutzen eigene Notenbereiche. Die Shift-Taste selbst sendet zusätzlich Note 3 auf Kanal 1. Für den Starlight braucht es also keine Shift-Ebene in CrateDeck. Die Shift-Varianten werden als eigene Bindings angelegt.
2. **Pad-Modi macht das Gerät selbst.** Die 4 Pads pro Deck senden je nach am Gerät gewähltem Modus andere Noten:

   | Modus | Noten |
   |---|---|
   | Hot Cue | 0x00–0x03 |
   | Hot Cue + Shift | 0x08–0x0B |
   | Loop | 0x10–0x13 |
   | FX | 0x20–0x23 |
   | FX + Shift | 0x28–0x2A |
   | Sampler | 0x30–0x33 |

   Die Pads senden auf **Kanal 7 (Deck A)** und **Kanal 8 (Deck B)**. CrateDeck kann daraus den aktiven Modus ablesen und den Pad-Modus in der Oberfläche mitschalten. Das ist besser, als selbst Modi zu verwalten.
3. **Jogwheels:**
   - Berührung der Oberseite: Note 0x08 (Deck A Kanal 2, Deck B Kanal 3; mit Shift Kanal 5/6).
   - Drehen mit Berührung: CC 0x0A.
   - Drehen am Rand: CC 0x09 (Pitch Bend).
   - Werte: 0x01 im Uhrzeigersinn, 0x7F dagegen (7-Bit mit Vorzeichen, je Nachricht ±1).
   - Mixxx rechnet mit **248 Schritten pro Umdrehung** bei 33⅓ U/min.
4. **Pitch-Fader** ist 14-Bit: MSB CC 0x08, LSB CC 0x28.
5. **Master- und Kopfhörer-Regler** steuern die eingebaute Soundkarte direkt. Sie senden zwar MIDI, werden aber **nicht belegt** (`ignore`). Mixxx macht es genauso.
6. **Werte abfragen:** `B0 7F 7F` bittet das Gerät, alle aktuellen Regler- und Faderwerte zu senden. CrateDeck schickt das beim Verbinden, damit die Software sofort die echten Stellungen kennt. Wichtig für Soft Takeover.
7. **Beleuchtung im Sockel (RGB):**
   - `90 24 00` schaltet die eingebaute Lichtshow aus, `90 24 7F` wieder ein. Mixxx schaltet sie beim Beenden wieder ein.
   - Danach steuert `91 23 vv` bzw. `92 23 vv` die Helligkeit links bzw. rechts. Mixxx legt den VU-Pegel des Decks darauf.
8. **LED-Werte:** Ein 0x7F, aus 0x00. Hot-Cue-Pads nutzen in Mixxx 0x7E für „gesetzt“. **Prüfen**, ob andere Werte andere Farben oder Helligkeiten ergeben.
9. **Vinyl-Taste** (Note 0x03 auf Kanal 2) schaltet Scratch für beide Decks. Die LED steuert die Software (`91 03 7F`/`00`).
10. **Zu prüfen:**
    - Im Mixxx-Mapping sendet die Sync-Leader-LED für Deck A auf Status 0x93, für Deck B auf 0x94. Die Eingänge für Shift + Sync liegen aber auf 0x94/0x95. Eine der beiden Angaben ist vermutlich verschoben.
    - Die Beschriftung „Volume Deck A“ bei Kanal 3 ist ein Schreibfehler im Original, gemeint ist Deck B.

## Vorschlag für die Belegung in CrateDeck

| Bedienelement | normal | mit Shift |
|---|---|---|
| Play | Play/Pause | Stutter (Play ab Cue) |
| Cue | Cue | zum Anfang |
| Sync | Sync | Sync-Master |
| PFL | Kopfhörer Deck | linke Taste: Cue/Master, rechte Taste: Split-Kopfhörer (wie Mixxx) |
| Vinyl | Scratch an/aus (beide Decks) | – |
| Jog oben | Scratch (bei Vinyl aus und laufendem Deck: Bend) | schnelles Spulen (×4) |
| Jog Rand | Pitch Bend | – |
| Pads Hot Cue | Hot Cue 1–4 setzen/anspringen | Hot Cue löschen |
| Pads Loop | Auto-Loop 1/2/4/8 Beats (CrateDeck: auch Rolls möglich) | – |
| Pads FX | FX 1–3 an/aus, Pad 4 FX-Einheit für das Deck | FX-Auswahl weiterschalten |
| Pads Sampler | Sampler-Slots 1–4 (Deck A) bzw. 5–8 (Deck B) | – |
| Filter | Filter des Kanals | FX-Einheit Wet/Parameter |
| Bass | EQ Low | FX-Einheit Parameter |
| Lautstärke, Crossfader, Pitch | wie beschriftet (Pitch mit Soft Takeover) | – |
| Master/Kopfhörer | **nicht belegt** (Hardware) | – |

## Eingänge laut Mixxx-Mapping

Kanäle 1–16 wie in CrateDeck gezählt, also Status 0x90 = Kanal 1.

| Kanal | Typ | Nr. (dez/hex) | Status | Mixxx-Gruppe | Mixxx-Steuerung | Optionen | Beschreibung im Mapping |
|---|---|---|---|---|---|---|---|
| 1 | CC | 0 / 0x00 | 0xB0 | `[Master]` | `crossfader` | normal | Crossfader |
| 1 | Note | 3 / 0x03 | 0x90 | `[Master]` | `DJCStarlight.shiftButton` | script-binding | Shift button |
| 2 | CC | 0 / 0x00 | 0xB1 | `[Channel1]` | `volume` | normal | Volume Deck A |
| 2 | CC | 1 / 0x01 | 0xB1 | `[QuickEffectRack1_[Channel1]]` | `super1` | normal | Filter Deck A |
| 2 | CC | 2 / 0x02 | 0xB1 | `[EqualizerRack1_[Channel1]_Effect1]` | `parameter1` | normal | EQ LOW Deck A |
| 2 | CC | 8 / 0x08 | 0xB1 | `[Channel1]` | `rate` | fourteen-bit-msb,soft-takeover |  |
| 2 | CC | 9 / 0x09 | 0xB1 | `[Channel1]` | `DJCStarlight.bendWheel` | script-binding | Jog-Wheel Pitch Bend |
| 2 | CC | 10 / 0x0A | 0xB1 | `[Channel1]` | `DJCStarlight.scratchWheel` | script-binding | Jog-Wheel Scratch (Held down) |
| 2 | CC | 40 / 0x28 | 0xB1 | `[Channel1]` | `rate` | fourteen-bit-lsb,soft-takeover |  |
| 2 | Note | 3 / 0x03 | 0x91 | `[Master]` | `DJCStarlight.vinylButton` | script-binding | Vinyl |
| 2 | Note | 5 / 0x05 | 0x91 | `[Channel1]` | `sync_enabled` | normal | Sync button |
| 2 | Note | 6 / 0x06 | 0x91 | `[Channel1]` | `cue_default` | normal | Cue button |
| 2 | Note | 7 / 0x07 | 0x91 | `[Channel1]` | `play` | normal | Play button |
| 2 | Note | 8 / 0x08 | 0x91 | `[Channel1]` | `DJCStarlight.wheelTouch` | script-binding | Jog Wheel Touch Deck A |
| 2 | Note | 12 / 0x0C | 0x91 | `[Channel1]` | `pfl` | normal | PFL button |
| 3 | CC | 0 / 0x00 | 0xB2 | `[Channel2]` | `volume` | normal | Volume Deck A |
| 3 | CC | 1 / 0x01 | 0xB2 | `[QuickEffectRack1_[Channel2]]` | `super1` | normal | Filter Deck A |
| 3 | CC | 2 / 0x02 | 0xB2 | `[EqualizerRack1_[Channel2]_Effect1]` | `parameter1` | normal | EQ LOW Deck B |
| 3 | CC | 8 / 0x08 | 0xB2 | `[Channel2]` | `rate` | fourteen-bit-msb,soft-takeover |  |
| 3 | CC | 9 / 0x09 | 0xB2 | `[Channel2]` | `DJCStarlight.bendWheel` | script-binding | Jog-Wheel Pitch Bend |
| 3 | CC | 10 / 0x0A | 0xB2 | `[Channel2]` | `DJCStarlight.scratchWheel` | script-binding | Jog-Wheel Scratch (Held down) |
| 3 | CC | 40 / 0x28 | 0xB2 | `[Channel2]` | `rate` | fourteen-bit-lsb,soft-takeover |  |
| 3 | Note | 5 / 0x05 | 0x92 | `[Channel2]` | `sync_enabled` | normal | Sync button |
| 3 | Note | 6 / 0x06 | 0x92 | `[Channel2]` | `cue_default` | normal | Cue button |
| 3 | Note | 7 / 0x07 | 0x92 | `[Channel2]` | `play` | normal | Play button |
| 3 | Note | 8 / 0x08 | 0x92 | `[Channel2]` | `DJCStarlight.wheelTouch` | script-binding | Jog Wheel Touch Deck B |
| 3 | Note | 12 / 0x0C | 0x92 | `[Channel2]` | `pfl` | normal | PFL button |
| 5 | CC | 1 / 0x01 | 0xb4 | `[EffectRack1_EffectUnit1]` | `super1` | normal | SHIFT + Filter |
| 5 | CC | 2 / 0x02 | 0xb4 | `[EffectRack1_EffectUnit1]` | `super1` | normal | SHIFT + Bass |
| 5 | CC | 10 / 0x0A | 0xB4 | `[Channel1]` | `DJCStarlight.scratchWheelShift` | script-binding | Jog-Wheel Seek (Held down + Shift) |
| 5 | Note | 5 / 0x05 | 0x94 | `[Channel1]` | `sync_leader` | normal | SHIFT + Sync: Sync Master |
| 5 | Note | 6 / 0x06 | 0x94 | `[Channel1]` | `start` | normal | SHIFT + Cue: REWIND to beginning |
| 5 | Note | 7 / 0x07 | 0x94 | `[Channel1]` | `play_stutter` | normal | SHIFT + Play: Play Stutter |
| 5 | Note | 8 / 0x08 | 0x94 | `[Channel1]` | `DJCStarlight.wheelTouchShift` | script-binding | Jog Wheel Shift Touch Deck A |
| 5 | Note | 12 / 0x0C | 0x94 | `[Master]` | `DJCStarlight.cueMaster` | script-binding | CUE Master |
| 6 | CC | 1 / 0x01 | 0xb5 | `[EffectRack1_EffectUnit2]` | `super1` | normal | SHIFT + Filter |
| 6 | CC | 2 / 0x02 | 0xb5 | `[EffectRack1_EffectUnit2]` | `super1` | normal | SHIFT + Bass |
| 6 | CC | 10 / 0x0A | 0xB5 | `[Channel1]` | `DJCStarlight.scratchWheelShift` | script-binding | Jog-Wheel Seek (Held down + Shift) |
| 6 | Note | 5 / 0x05 | 0x95 | `[Channel2]` | `sync_leader` | normal | SHIFT + Sync: Sync Master |
| 6 | Note | 6 / 0x06 | 0x95 | `[Channel2]` | `start` | normal | SHIFT + Cue: REWIND to beginning |
| 6 | Note | 7 / 0x07 | 0x95 | `[Channel2]` | `play_stutter` | normal | SHIFT + Play: Play Stutter |
| 6 | Note | 8 / 0x08 | 0x95 | `[Channel2]` | `DJCStarlight.wheelTouchShift` | script-binding | Jog Wheel Shift Touch Deck B |
| 6 | Note | 12 / 0x0C | 0x95 | `[Master]` | `DJCStarlight.cueMix` | script-binding | Headphone CUE + MIX |
| 7 | Note | 0 / 0x00 | 0x96 | `[Channel1]` | `hotcue_1_activate` | normal | PAD 1 |
| 7 | Note | 1 / 0x01 | 0x96 | `[Channel1]` | `hotcue_2_activate` | normal | PAD 2 |
| 7 | Note | 2 / 0x02 | 0x96 | `[Channel1]` | `hotcue_3_activate` | normal | PAD 3 |
| 7 | Note | 3 / 0x03 | 0x96 | `[Channel1]` | `hotcue_4_activate` | normal | PAD 4 |
| 7 | Note | 8 / 0x08 | 0x96 | `[Channel1]` | `hotcue_1_clear` | normal | PAD 1 |
| 7 | Note | 9 / 0x09 | 0x96 | `[Channel1]` | `hotcue_2_clear` | normal | PAD 2 |
| 7 | Note | 10 / 0x0A | 0x96 | `[Channel1]` | `hotcue_3_clear` | normal | PAD 3 |
| 7 | Note | 11 / 0x0B | 0x96 | `[Channel1]` | `hotcue_4_clear` | normal | PAD 4 |
| 7 | Note | 16 / 0x10 | 0x96 | `[Channel1]` | `beatloop_1_toggle` | normal | Loop 1 Beat (Pad 1) |
| 7 | Note | 17 / 0x11 | 0x96 | `[Channel1]` | `beatloop_2_toggle` | normal | Loop 2 Beat (Pad 2) |
| 7 | Note | 18 / 0x12 | 0x96 | `[Channel1]` | `beatloop_4_toggle` | normal | Loop 4 Beat (Pad 3) |
| 7 | Note | 19 / 0x13 | 0x96 | `[Channel1]` | `beatloop_8_toggle` | normal | Loop 8 Beat (Pad 4) |
| 7 | Note | 32 / 0x20 | 0x96 | `[EffectRack1_EffectUnit1_Effect1]` | `enabled` | normal | (Pad 1) |
| 7 | Note | 33 / 0x21 | 0x96 | `[EffectRack1_EffectUnit1_Effect2]` | `enabled` | normal | (Pad 2) |
| 7 | Note | 34 / 0x22 | 0x96 | `[EffectRack1_EffectUnit1_Effect3]` | `enabled` | normal | (Pad 3) |
| 7 | Note | 35 / 0x23 | 0x96 | `[EffectRack1_EffectUnit1]` | `group_[Channel1]_enable` | normal | (Pad 4) |
| 7 | Note | 40 / 0x28 | 0x96 | `[EffectRack1_EffectUnit1_Effect1]` | `effect_selector` | normal | SHIFT + (Pad 1) |
| 7 | Note | 41 / 0x29 | 0x96 | `[EffectRack1_EffectUnit1_Effect2]` | `effect_selector` | normal | SHIFT + (Pad 2) |
| 7 | Note | 42 / 0x2A | 0x96 | `[EffectRack1_EffectUnit1_Effect3]` | `effect_selector` | normal | SHIFT + (Pad 3) |
| 7 | Note | 48 / 0x30 | 0x96 | `[Sampler1]` | `cue_gotoandplay` | normal | PAD 1 |
| 7 | Note | 49 / 0x31 | 0x96 | `[Sampler2]` | `cue_gotoandplay` | normal | PAD 2 |
| 7 | Note | 50 / 0x32 | 0x96 | `[Sampler3]` | `cue_gotoandplay` | normal | PAD 3 |
| 7 | Note | 51 / 0x33 | 0x96 | `[Sampler4]` | `cue_gotoandplay` | normal | PAD 4 |
| 8 | Note | 0 / 0x00 | 0x97 | `[Channel2]` | `hotcue_1_activate` | normal | PAD 1 |
| 8 | Note | 1 / 0x01 | 0x97 | `[Channel2]` | `hotcue_2_activate` | normal | PAD 2 |
| 8 | Note | 2 / 0x02 | 0x97 | `[Channel2]` | `hotcue_3_activate` | normal | PAD 3 |
| 8 | Note | 3 / 0x03 | 0x97 | `[Channel2]` | `hotcue_4_activate` | normal | PAD 4 |
| 8 | Note | 8 / 0x08 | 0x97 | `[Channel2]` | `hotcue_1_clear` | normal | PAD 1 |
| 8 | Note | 9 / 0x09 | 0x97 | `[Channel2]` | `hotcue_2_clear` | normal | PAD 2 |
| 8 | Note | 10 / 0x0A | 0x97 | `[Channel2]` | `hotcue_3_clear` | normal | PAD 3 |
| 8 | Note | 11 / 0x0B | 0x97 | `[Channel2]` | `hotcue_4_clear` | normal | PAD 4 |
| 8 | Note | 16 / 0x10 | 0x97 | `[Channel2]` | `beatloop_1_toggle` | normal | Loop 1 Beat (Pad 1) |
| 8 | Note | 17 / 0x11 | 0x97 | `[Channel2]` | `beatloop_2_toggle` | normal | Loop 2 Beat (Pad 2) |
| 8 | Note | 18 / 0x12 | 0x97 | `[Channel2]` | `beatloop_4_toggle` | normal | Loop 4 Beat (Pad 3) |
| 8 | Note | 19 / 0x13 | 0x97 | `[Channel2]` | `beatloop_8_toggle` | normal | Loop 8 Beat (Pad 4) |
| 8 | Note | 32 / 0x20 | 0x97 | `[EffectRack1_EffectUnit2_Effect1]` | `enabled` | normal | (Pad 1) |
| 8 | Note | 33 / 0x21 | 0x97 | `[EffectRack1_EffectUnit2_Effect2]` | `enabled` | normal | (Pad 2) |
| 8 | Note | 34 / 0x22 | 0x97 | `[EffectRack1_EffectUnit2_Effect3]` | `enabled` | normal | (Pad 3) |
| 8 | Note | 35 / 0x23 | 0x97 | `[EffectRack1_EffectUnit2]` | `group_[Channel2]_enable` | normal | (Pad 4) |
| 8 | Note | 40 / 0x28 | 0x97 | `[EffectRack1_EffectUnit2_Effect1]` | `effect_selector` | normal | SHIFT +(Pad 1) |
| 8 | Note | 41 / 0x29 | 0x97 | `[EffectRack1_EffectUnit2_Effect2]` | `effect_selector` | normal | SHIFT +(Pad 2) |
| 8 | Note | 42 / 0x2A | 0x97 | `[EffectRack1_EffectUnit2_Effect3]` | `effect_selector` | normal | SHIFT +(Pad 3) |
| 8 | Note | 48 / 0x30 | 0x97 | `[Sampler5]` | `cue_gotoandplay` | normal | PAD 1 |
| 8 | Note | 49 / 0x31 | 0x97 | `[Sampler6]` | `cue_gotoandplay` | normal | PAD 2 |
| 8 | Note | 50 / 0x32 | 0x97 | `[Sampler7]` | `cue_gotoandplay` | normal | PAD 3 |
| 8 | Note | 51 / 0x33 | 0x97 | `[Sampler8]` | `cue_gotoandplay` | normal | PAD 4 |

## LED-Ausgänge laut Mixxx-Mapping

| Kanal | Typ | Nr. (dez/hex) | Status | Mixxx-Gruppe | Zustand | an | aus |
|---|---|---|---|---|---|---|---|
| 2 | Note | 7 / 0x07 | 0x91 | `[Channel1]` | `play_indicator` | 0x7f | 0x0 |
| 2 | Note | 6 / 0x06 | 0x91 | `[Channel1]` | `cue_indicator` | 0x7f | 0x0 |
| 2 | Note | 5 / 0x05 | 0x91 | `[Channel1]` | `sync_enabled` | 0x7f | 0x0 |
| 4 | Note | 5 / 0x05 | 0x93 | `[Channel1]` | `sync_leader` | 0x7f | 0x0 |
| 3 | Note | 7 / 0x07 | 0x92 | `[Channel2]` | `play_indicator` | 0x7f | 0x0 |
| 3 | Note | 6 / 0x06 | 0x92 | `[Channel2]` | `cue_indicator` | 0x7f | 0x0 |
| 3 | Note | 5 / 0x05 | 0x92 | `[Channel2]` | `sync_enabled` | 0x7f | 0x0 |
| 5 | Note | 5 / 0x05 | 0x94 | `[Channel2]` | `sync_leader` | 0x7f | 0x0 |
| 2 | Note | 12 / 0x0C | 0x91 | `[Channel1]` | `pfl` | 0x7f | 0x0 |
| 3 | Note | 12 / 0x0C | 0x92 | `[Channel2]` | `pfl` | 0x7f | 0x0 |
| 7 | Note | 0 / 0x00 | 0x96 | `[Channel1]` | `hotcue_1_enabled` | 0x7E | – |
| 7 | Note | 1 / 0x01 | 0x96 | `[Channel1]` | `hotcue_2_enabled` | 0x7E | – |
| 7 | Note | 2 / 0x02 | 0x96 | `[Channel1]` | `hotcue_3_enabled` | 0x7E | – |
| 7 | Note | 3 / 0x03 | 0x96 | `[Channel1]` | `hotcue_4_enabled` | 0x7E | – |
| 8 | Note | 0 / 0x00 | 0x97 | `[Channel2]` | `hotcue_1_enabled` | 0x7E | – |
| 8 | Note | 1 / 0x01 | 0x97 | `[Channel2]` | `hotcue_2_enabled` | 0x7E | – |
| 8 | Note | 2 / 0x02 | 0x97 | `[Channel2]` | `hotcue_3_enabled` | 0x7E | – |
| 8 | Note | 3 / 0x03 | 0x97 | `[Channel2]` | `hotcue_4_enabled` | 0x7E | – |
| 7 | Note | 8 / 0x08 | 0x96 | `[Channel1]` | `hotcue_1_enabled` | 0x7E | – |
| 7 | Note | 9 / 0x09 | 0x96 | `[Channel1]` | `hotcue_2_enabled` | 0x7E | – |
| 7 | Note | 10 / 0x0A | 0x96 | `[Channel1]` | `hotcue_3_enabled` | 0x7E | – |
| 7 | Note | 11 / 0x0B | 0x96 | `[Channel1]` | `hotcue_4_enabled` | 0x7E | – |
| 8 | Note | 8 / 0x08 | 0x97 | `[Channel2]` | `hotcue_1_enabled` | 0x7E | – |
| 8 | Note | 9 / 0x09 | 0x97 | `[Channel2]` | `hotcue_2_enabled` | 0x7E | – |
| 8 | Note | 10 / 0x0A | 0x97 | `[Channel2]` | `hotcue_3_enabled` | 0x7E | – |
| 8 | Note | 11 / 0x0B | 0x97 | `[Channel2]` | `hotcue_4_enabled` | 0x7E | – |
| 7 | Note | 16 / 0x10 | 0x96 | `[Channel1]` | `beatloop_1_enabled` | 0x7F | – |
| 7 | Note | 17 / 0x11 | 0x96 | `[Channel1]` | `beatloop_2_enabled` | 0x7F | – |
| 7 | Note | 18 / 0x12 | 0x96 | `[Channel1]` | `beatloop_4_enabled` | 0x7F | – |
| 7 | Note | 19 / 0x13 | 0x96 | `[Channel1]` | `beatloop_8_enabled` | 0x7F | – |
| 8 | Note | 16 / 0x10 | 0x97 | `[Channel2]` | `beatloop_1_enabled` | 0x7F | – |
| 8 | Note | 17 / 0x11 | 0x97 | `[Channel2]` | `beatloop_2_enabled` | 0x7F | – |
| 8 | Note | 18 / 0x12 | 0x97 | `[Channel2]` | `beatloop_4_enabled` | 0x7F | – |
| 8 | Note | 19 / 0x13 | 0x97 | `[Channel2]` | `beatloop_8_enabled` | 0x7F | – |
| 7 | Note | 32 / 0x20 | 0x96 | `[EffectRack1_EffectUnit1_Effect1]` | `enabled` | 0x7F | – |
| 7 | Note | 33 / 0x21 | 0x96 | `[EffectRack1_EffectUnit1_Effect2]` | `enabled` | 0x7F | – |
| 7 | Note | 34 / 0x22 | 0x96 | `[EffectRack1_EffectUnit1_Effect3]` | `enabled` | 0x7F | – |
| 7 | Note | 35 / 0x23 | 0x96 | `[EffectRack1_EffectUnit1]` | `group_[Channel1]_enable` | 0x7F | – |
| 8 | Note | 32 / 0x20 | 0x97 | `[EffectRack1_EffectUnit2_Effect1]` | `enabled` | 0x7F | – |
| 8 | Note | 33 / 0x21 | 0x97 | `[EffectRack1_EffectUnit2_Effect2]` | `enabled` | 0x7F | – |
| 8 | Note | 34 / 0x22 | 0x97 | `[EffectRack1_EffectUnit2_Effect3]` | `enabled` | 0x7F | – |
| 8 | Note | 35 / 0x23 | 0x97 | `[EffectRack1_EffectUnit2]` | `group_[Channel2]_enable` | 0x7F | – |
| 7 | Note | 48 / 0x30 | 0x96 | `[Sampler1]` | `play_indicator` | 0x7F | – |
| 7 | Note | 49 / 0x31 | 0x96 | `[Sampler2]` | `play_indicator` | 0x7F | – |
| 7 | Note | 50 / 0x32 | 0x96 | `[Sampler3]` | `play_indicator` | 0x7F | – |
| 7 | Note | 51 / 0x33 | 0x96 | `[Sampler4]` | `play_indicator` | 0x7F | – |
| 8 | Note | 48 / 0x30 | 0x97 | `[Sampler5]` | `play_indicator` | 0x7F | – |
| 8 | Note | 49 / 0x31 | 0x97 | `[Sampler6]` | `play_indicator` | 0x7F | – |
| 8 | Note | 50 / 0x32 | 0x97 | `[Sampler7]` | `play_indicator` | 0x7F | – |
| 8 | Note | 51 / 0x33 | 0x97 | `[Sampler8]` | `play_indicator` | 0x7F | – |

## Umsetzung in CrateDeck (`mappings/hercules-djcontrol-starlight.toml`)

Gebaut aus den Tabellen oben, `verified = false`. Abweichungen vom Vorschlag und offene Punkte:

- **FX-Pads:** CrateDeck hat keine Effekt-Slots 1–3 pro Deck. Die FX-Pads schalten den FX-Pad-Modus
  von CrateDeck (Slip, Reverse, Censor, Brake); die Shift-Pads (0x28–0x2A) sind dieselben Pads mit Shift.
- **Shift + Filter / Bass** steuern Wet und Parameter der FX-Einheit des Decks (`fx1`/`fx2`).
- **Shift + Play** = Stutter, **Shift + Cue** = zum Anfang, **Shift + Sync** = Sync-Master,
  **Shift + Jog** = Spulen (×4, `jog_seek`).
- **Sampler:** Deck A = Pad 1–4, Deck B = Pad 5–8 des Samplers (Seite wie im Sampler gewählt).
- **Nicht belegt:** Vinyl-Taste (Scratch ist immer an), Shift + PFL (Cue/Master, Split),
  Sync-Leader-LEDs (Status 0x93/0x94 laut Referenz unsicher), Master- und Kopfhörer-Regler
  (Nummern fehlen in der Referenz; mit dem Monitor ermitteln und als `ignore` eintragen).
- **Jog:** `ticks_per_rev = 248`, Werte 0x01 / 0x7F (Zweierkomplement).
- **Beim Verbinden:** `B0 7F 7F` (alle Reglerwerte abfragen). Mit der Beleuchtung *Pegel* oder *aus*
  zusätzlich `90 24 00` (Lichtshow aus) und beim Trennen `90 24 7F`; *Pegel* legt den VU des Decks
  auf `91 23` / `92 23`.
- **Test:** `tests/midi/starlight-reference.rec` enthält jede verwendete Nachricht der Referenz einmal und
  den erwarteten Eintrag (`starlight_reference_drives_the_mapping`).

Dazu kommen aus dem Skript: `91 03` Vinyl-LED, `91 0C`/`92 0C` unter Shift für Cue/Master bzw. Split, `91 23`/`92 23` Sockel-Beleuchtung, `90 24` Lichtshow des Geräts an/aus, `B0 7F 7F` Werte abfragen.
