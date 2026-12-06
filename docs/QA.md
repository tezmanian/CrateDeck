# Manueller Testdurchlauf vor einem Release

Ein kurzer Durchlauf vor jedem Release, auf mindestens einem System mit
echtem Audiogerät, möglichst mit einem MIDI-Controller. Pro Punkt eine Aktion
und das erwartete Ergebnis. Abhaken; Abweichungen mit Version, System und
`cratedeck.log` als Issue melden.

**Vorbereitung:** frisches Paket aus dem Release-Workflow (nicht `cargo run`).
Ein Ordner mit etwa 20 Tracks (MP3, FLAC, WAV, AAC/M4A), darunter eine Datei
ohne Tags, eine 0-Byte-Datei und eine absichtlich beschädigte Datei.

## 1. Start und Audio

- [ ] **Erststart ohne Einstellungen** (Datenordner umbenennen): Das Fenster
  öffnet sich, Audio läuft auf dem Standardgerät und die Kopfzeile zeigt Gerät,
  Rate und Latenz.
- [ ] **Start mit 0.4.0-Daten** (Datenordner einer 0.4.0-Installation):
  Bibliothek, Playlists, Hot Cues, korrigierte Grids und Einstellungen (Sprache,
  Zoom, Tastatur) sind unverändert da.
- [ ] **Ohne Ausgabegerät starten** (alle Geräte deaktiviert): Die App startet,
  die Kopfzeile zeigt „Kein Gerät (stumm)“, und die Bedienung funktioniert.
- [ ] **Gerät während der Wiedergabe abziehen:** kein Absturz. Oben erscheint
  rot „Audiogerät getrennt – neu verbinden“, die Statuszeile meldet es.
- [ ] **Wieder anstecken und auf „neu verbinden“ klicken:** Ton ist wieder da,
  geladene Tracks stehen an ihrer Position, und kein Deck startet von selbst.
- [ ] **Einstellungen → Audio:** Puffergröße 128/256/512 wählen. Bei 256 gibt
  es keine Aussetzer (Zähler „Dropouts“ bleibt 0).
- [ ] **Absturzhinweis:** Mit `CRATEDECK_PANIC_TEST=1` starten, dann normal
  starten. Ein Fenster „CrateDeck wurde unerwartet beendet“ zeigt den Pfad zu
  `cratedeck-crash.log`, darin stehen Ursache und Backtrace.

## 2. Bibliothek und Import

- [ ] **Ordner importieren:** Alle Tracks erscheinen, die Analyse läuft im
  Hintergrund, BPM und Tonart werden nachgetragen, und die UI ruckelt nicht.
- [ ] **Datei ohne Tags:** Der Titel ist der Dateiname, Artist bleibt leer.
- [ ] **0-Byte- und beschädigte Datei laden:** Die Statuszeile meldet
  verständlich „Datei ist leer“ bzw. „beschädigt“, und das Deck hängt nicht
  auf „Lade …“.
- [ ] **Suche** (Strg+F, z. B. „124 8A“): Die Treffer kommen sofort.
- [ ] **Sortieren** nach BPM und Tonart: Die Reihenfolge stimmt.
- [ ] **Playlist und Crate anlegen, Tracks hineinziehen, umbenennen,
  löschen:** Nach einem Neustart ist alles noch da.
- [ ] **Rekordbox-XML / Traktor-NML importieren:** Cues, Grid und Playlists
  werden übernommen.
- [ ] **Neue Datei in einen beobachteten Ordner kopieren:** Sie erscheint
  automatisch.
- [ ] **Übernahme einer echten alten Bibliothek:** Datenordner einer 0.5-Installation
  (mit `library.redb`) verwenden. Beim ersten Start erscheint ab einer Sekunde ein
  Fortschrittsfenster, danach meldet die Statuszeile Tracks, Listen und Verlauf.
  Tracks, Hot Cues, Grid-Marker, Mix-Punkte, Playlists (Reihenfolge, Mehrfacheinträge),
  Crates und Verlauf sind vollständig da; `library.sqlite` existiert, `library.redb.bak`
  liegt daneben.
- [ ] **`library.sqlite` mit DB Browser for SQLite öffnen** (CrateDeck beendet):
  Tabellen `tracks`, `hot_cues`, `grid_markers`, `lists`, `list_items`, `history`
  sind lesbar.
- [ ] **Sicherung:** Nach dem Start liegt `backups/library-<Datum>.sqlite` im
  Datenordner. Einstellungen → Bibliothek → „Sicherung wiederherstellen …“ zeigt sie
  mit Anzahl Tracks; Wiederherstellen fragt nach und legt vorher eine Sicherung an.
- [ ] **Datei → CrateDeck sichern …, dann Sicherung einspielen …** (am besten auf
  einem zweiten Rechner): Bibliothek, Einstellungen, MIDI-Mapping und Sampler-Banken
  sind wieder da.
- [ ] **Datei → Bibliothek exportieren …** als JSON und als CSV, einmal ganz, einmal
  nur eine Playlist: Die CSV öffnet sich mit Umlauten korrekt in einer
  Tabellenkalkulation.

## 2a. Bibliothek ausbauen

- [ ] **Mehrfachauswahl:** Shift-Klick, Strg/Cmd-Klick, Strg/Cmd+A; die Auswahl
  in eine Playlist ziehen (alle kommen an), „Aus der Bibliothek entfernen“ fragt
  nach und entfernt alle.
- [ ] **Spalten:** Rechtsklick auf den Kopf, Album, Bewertung, Farbe, Cover
  einblenden; eine Spalte ziehen und breiter machen – nach einem Neustart
  ist alles so. Sterne in der Spalte anklicken setzt die Bewertung.
- [ ] **Suchsyntax:** `bpm:120-128 key:8A~ -genre:techno` liefert das
  Erwartete; `foo:bar` zeigt ein ⚠; das **?** zeigt die Hilfe.
- [ ] **Cover:** erscheinen nach kurzer Zeit in der Spalte und im Deck-Kopf,
  ohne dass die Tabelle ruckelt (Ordner mit vielen Tracks).
- [ ] **Fehlende Datei:** eine Datei umbenennen – nach spätestens 20 s grau mit
  ⚠; „Datei suchen …“ verknüpft sie neu, Cues bleiben. Eine Datei innerhalb
  eines beobachteten Ordners verschieben: Der Track folgt von selbst.
- [ ] **Tag-Editor:** drei Tracks, nur das Genre ändern – nur das Genre ändert
  sich. Mit „Tags in Dateien schreiben“: eine MP3, FLAC und M4A danach in
  einem anderen Programm prüfen; ein Track auf einem Deck wird übersprungen.
- [ ] **Playlist-Ordner:** Ordner anlegen, Unterordner, Listen hineinziehen,
  umbenennen, Ordner löschen (Inhalt rückt hoch); nach einem Neustart gleich.
- [ ] **Import mit Ordneransicht** und **„als Crates spiegeln“:** Ordnerbaum
  in der Seitenleiste, Schalter „inkl. Unterordner“; eine neue Datei in einen
  gespiegelten Ordner kopieren – sie landet in der Crate (↻); „Verbindung
  lösen“ stoppt das.
- [ ] **Smart Playlist:** `bpm:>=124 rating:>=3`, Höchstens 10, Sortierung
  BPM – die Liste ändert sich, wenn ein Track eine Bewertung bekommt.
- [ ] **Duplikate:** eine Datei doppelt importieren (Kopie mit anderem Namen):
  Datei → Duplikate finden zeigt die Gruppe; Zusammenführen behält Cues,
  Listeneinträge und Bewertung.
- [ ] **Sitzungen:** Rechtsklick auf Verlauf → Neue Sitzung beginnen, zwei
  Tracks spielen – eine neue Sitzung; „Als Playlist speichern“ und
  „Tracklist als Text exportieren“.
- [ ] **Export:** Datei → Als rekordbox-XML exportieren … und in rekordbox
  importieren: Tracks, Cues, Grid und Ordner kommen an. M3U8 einer Playlist
  in einem Player öffnen.
- [ ] **Externes Laufwerk:** Musikordner auf einem USB-Stick importieren,
  Stick abziehen – nach wenigen Sekunden sind die Tracks grau mit ⏏ (nicht ⚠),
  Laden meldet „Laufwerk ‚Name‘ ist nicht verbunden“, „Nur verbundene
  Laufwerke“ blendet sie aus. Eine Analyse auf dem Stick läuft dabei
  sauber aus. Wieder anstecken: Statuszeile „Laufwerk … verbunden – n neue
  Tracks“, die Analyse läuft weiter.
- [ ] **Anderer Laufwerksbuchstabe:** (Windows: Datenträgerverwaltung,
  Linux/macOS: anderer Mount-Punkt) – die Pfade werden umgeschrieben, auch
  Sample-Ordner und Sampler-Banken.
- [ ] **Vorschläge:** Track auf Deck A spielen, „Vorschläge“ – passende Tracks
  mit Grund; Doppelklick lädt auf Deck B.
- [ ] **MCP:** `search_library` mit `bpm:120-128`, `list_playlists` zeigt
  Smart Playlists, `get_playlist` liest eine Smart Playlist.
- [ ] **Auswahl und Suche:** 4 Tracks wählen, Suche blendet einen aus – Anzeige
  „3 ausgewählt“, „Entfernen“ nennt 3 und entfernt 3.
- [ ] **Laufwerk unter neuem Buchstaben** während einer Analyse: nach dem
  Wiederanstecken läuft die Analyse weiter, „Laufwerk … verbunden – n neue Tracks“.
- [ ] **Duplikate zusammenführen** mit gespielten Tracks: die Sitzung im Verlauf
  hat danach gleich viele Einträge.
- [ ] **Vorhören:** Track wählen, Leertaste – nur auf dem Kopfhörer hörbar
  (Master-Pegel bleibt still), Start ab erstem Hot Cue bzw. 30 %, ohne
  spürbare Verzögerung; Klick in die Mini-Übersicht springt; Leertaste stoppt.
  Track auf getrenntem Laufwerk: freundlicher Hinweis.
- [ ] **Phrasen:** Track neu analysieren – farbige Bänder in der Übersicht
  (Intro, Drop, Break, Outro passen hörbar); mit „Hot Cues an Phrasengrenzen“
  bleiben belegte Pads unverändert; Automix steigt am Intro-Ende ein.
- [ ] **Gesang:** Stems für einen Track mit Gesang berechnen – rosa Markierung
  oben in der Übersicht; `vocals:intro` und `vocals:none` liefern Passendes.
- [ ] **50 000 Tracks** (z. B. durch Testdaten): Suche, Sortieren und Scrollen
  bleiben flüssig (Statuszeile „UI … Hz“).

## 3. Decks, Sync und Grid

- [ ] **Track auf A und B ziehen, Play, Cue (CDJ-Verhalten):** Cue im Stand
  setzt den Cue-Punkt, gehalten spielt er an, beim Loslassen springt er zurück.
- [ ] **SYNC auf B:** Tempo und Phase passen zu A, die Beats laufen hörbar
  übereinander.
- [ ] **Pitch ±8/16/50 % mit KEYLOCK an und aus:** Die Tonhöhe bleibt bzw.
  ändert sich wie erwartet.
- [ ] **Hot Cues 1–8 setzen, anspringen, per Rechtsklick löschen:** Nach dem
  erneuten Laden sind sie gespeichert.
- [ ] **Auto-Loop 4, ½, 2×, Beat Jump:** bleibt im Takt (QUANT an).
- [ ] **GRID-Modus:** Downbeat hier, ±1 ms, BPM ±0,01, Tap Tempo. Das Grid
  sitzt danach auf den Beats, LOCK schützt es vor einer erneuten Analyse.
- [ ] **Track mit gespieltem Schlagzeug analysieren** (Rock, Funk, Live):
  In der Bibliothek steht „~“ vor der BPM, der Tooltip zeigt den Bereich, und
  das Raster sitzt über den ganzen Track auf den Schlägen.
- [ ] **Elektronischer Track:** bleibt bei einem Marker (kein „~“).
- [ ] **GRID-Modus, MARKER → „Marker hier setzen“, dann BPM +0,01 mehrfach:**
  Nur der Abschnitt ab dem Marker ändert sich, die Fähnchen zeigen das Tempo.
- [ ] **MARKER → vorheriger/nächster Marker, Marker löschen, Raster
  vereinfachen:** Springen und Löschen wirken, „vereinfachen“ ergibt ein
  konstantes Raster.
- [ ] **RESET bei variablem Raster:** fragt nach „Ergebnis der Analyse“ oder
  „konstantes Raster“, beides wirkt.
- [ ] **SYNC mit einem Track mit Tempowechsel:** Das andere Deck folgt über
  den Marker hinweg ohne Versatz oder Sprung, die Phasenanzeige bleibt grün.
- [ ] **Loop und Beat Jump über einen Marker hinweg:** bleiben im Takt.
- [ ] **rekordbox-XML / Traktor-NML mit mehreren Tempo-Markern importieren:**
  Die Marker erscheinen im GRID-Modus.

## 3a. Performance: Jog, Slip, Kanal-FX, EQ, Link

- [ ] **Jog per MIDI:** „Jog berühren“ und „Jog drehen“ lernen, die Kodierung
  passend wählen (Einstellungen → MIDI). Berühren stoppt die Platte, Drehen
  scratcht vor und zurück, Loslassen läuft in etwa 0,2 s wieder auf Tempo an.
  Am Rand gedreht: Pitch Bend.
- [ ] **Empfindlichkeit:** „33⅓ U/min“ – eine Umdrehung bewegt 1,8 s Audio.
  Falsche „Schritte pro Umdrehung“ machen es merklich zu schnell/langsam.
- [ ] **Maus-Scratch:** Große Waveform eines laufenden Decks halten und ziehen
  scratcht, ohne Knacken; bei pausiertem Deck spult Ziehen. Einstellung aus →
  Ziehen spult immer.
- [ ] **Keylock beim Scratchen:** Mit KEYLOCK folgt die Tonhöhe beim Scratchen
  der Geschwindigkeit; danach klingt der Track wieder in seiner Tonart.
- [ ] **SLIP + Loop 1 Beat für 2 Takte, dann beenden:** Der Track läuft im Takt
  weiter (SLIP-Linie in der Waveform), mit SYNC bleibt die Phasenanzeige grün.
- [ ] **SLIP + Scratch / Hot Cue halten / Reverse:** nach dem Loslassen im Takt.
- [ ] **Roll 1/8 … 1 (Loop-Modus, zweite Reihe) und Censor:** Loslassen springt
  immer im Takt zurück, auch ohne SLIP; ein vorher gesetzter Loop bleibt.
- [ ] **Brake / Spinback** mit 1 Beat, 2 s, 4 s: bremst über die eingestellte
  Zeit bis zum Stopp; Play während des Bremsens läuft wieder an.
- [ ] **Kanal-FX:** Jeden Effekt der Leiste wählen und den Kanalregler links
  und rechts drehen: hörbar, Mitte = unverändert. Dub Echo und Space klingen
  nach dem Zurückdrehen aus. Regler-Beschriftung folgt dem Effekt.
- [ ] **Automix mit Kanal-FX ≠ Filter:** Der Hochpass beim Übergang wirkt,
  der Kanalregler wird dabei nicht verstellt.
- [ ] **EQ-Modelle** (Einstellungen → Audio) während der Wiedergabe
  umschalten: kein Knacken. Klassisch: linker Anschlag ≈ −26 dB (Band hörbar
  leiser, nicht weg); Isolator: Band ganz weg; 2 Bänder: MID wirkungslos.
  Kill-Tasten löschen das Band in allen Modellen.
- [ ] **Mix Point Link:** A läuft, auf B liegt ein Track. *LINK B* an A: beide
  Decks zeigen Link und Countdown, B steht am Mix-In. Am Mix-Out startet B
  taktgenau und gesynct, Fader/EQ bleiben, wie sie waren.
- [ ] **Link abbrechen** (nochmal klicken, Play/Cue an B, A stoppen): B startet
  nicht. Rechtsklick → „Übergang wie Automix“: der Übergang läuft automatisch.
- [ ] **MCP:** `link_mix_points`, `set_master` mit `channel_fx`/`eq_model`,
  `deck_control` `slip_on`/`brake`: wirken, `get_status` zeigt die Werte.

## 4. Stems

- [ ] **Track laden:** Die Stems werden getrennt (Fortschritt sichtbar), danach
  steht „DSP · live“ oder „KI“ am Deck.
- [ ] **Stem-Lautstärke, Stummschalten, Filter je Stem:** keine Klicks;
  Acapella/Instrumental-Pad und zweiter Druck stellen den Zustand wieder her.
- [ ] **Echo nur auf Vocals** (Rechtsklick auf A/B an der FX-Einheit):
  Das Echo klingt nach dem Stummschalten der Vocals aus.
- [ ] **KI-Modell** (Einstellungen → Stem-Trennung): Download, danach trennt
  „Stems vorberechnen“ eine Datei und speichert sie.

## 5. Key

- [ ] **KEY-Pads −3 … +3:** Die Tonart im Deck-Kopf ändert sich, das Tempo
  bleibt.
- [ ] **KEY SYNC:** passt zur anderen Tonart. Ein zweiter Druck setzt auf 0
  zurück.
- [ ] **Filter „Passt zu Deck A“:** zeigt die harmonisch passenden Tracks zur
  *gespielten* Tonart.

## 6. Sampler

- [ ] **Sample auf ein Pad ziehen, One-Shot, Gate, Loop:** Loops laufen
  synchron zum Master-Tempo und starten mit QUANT auf dem Beat.
- [ ] **Bankverwaltung:** neu, umbenennen, duplizieren, löschen. ZIP-Export
  und Import auf einem anderen Rechner liefern dieselben Pads.
- [ ] **Sample aufnehmen** (4 Beats vom Master): Die Datei landet im
  Sample-Ordner, ist auf dem Pad und läuft als Loop im Takt.
- [ ] **Sampler-Kanal:** Lautstärke, Filter und PFL wirken, und der Sampler ist
  in der Aufnahme zu hören.

## 7. Automix

- [ ] **Playlist per Rechtsklick „Playlist an Automix senden“, dann START:**
  Der erste Track beginnt am Mix-In (keine Stille am Anfang).
- [ ] **Übergang** (EQ-Wechsel, 32 Beats): Der neue Track startet auf dem Takt,
  die Bässe wechseln in der Mitte, und danach läuft das Tempo zum Original
  zurück.
- [ ] **Crossfade und Filter, 8 und 64 Beats, Echo-Out:** Alle Varianten
  klingen sauber und enden mit gestopptem, geleertem altem Deck.
- [ ] **Tracks mit mehr als 8 % Tempounterschied:** Es gibt einen kurzen
  Crossfade ohne Sync.
- [ ] **Während Automix einen Fader oder EQ bewegen:** Automix pausiert sofort
  („Automix pausiert – übernehmen?“), „Fortsetzen“ macht weiter.
- [ ] **ÜBERGANG JETZT, ANDERER TRACK, Reihenfolge per Ziehen ändern:**
  Alles wirkt beim nächsten Übergang.
- [ ] **Mix-In/Mix-Out von Hand** (Rechtsklick in der Waveform): Die Marken
  erscheinen, und der Übergang nutzt sie.
- [ ] **Ende der Liste mit „Passende Tracks anhängen“:** Automix spielt mit
  harmonisch passenden Tracks weiter.

## 8. Vier Decks

- [ ] **Ansicht → Anzahl Decks: 4:** Umschalter A/C und B/D, vier Waveforms,
  Mixer C A B D. Bei 1440×900 passt alles ohne Scrollen.
- [ ] **Crossfader-Zuordnung L / – / R pro Kanal:** wirkt hörbar.
- [ ] **Sync-Master per Rechtsklick auf SYNC wechseln:** Kein Deck springt.
- [ ] **Zurück auf 2 Decks:** Alles sieht aus wie vorher, C und D sind pausiert.

## 9. MIDI und Controller

- [ ] **Controller wählen, „Lernen“ für Play A, Fader A, Crossfader:**
  reagiert ohne spürbare Verzögerung.
- [ ] **Mapping exportieren, App neu starten, Mapping laden:** Alle
  Zuordnungen sind wieder da.
- [ ] **Seitenumschaltung** (4 Decks): Dieselbe Taste steuert nach dem
  Umschalten Deck C. LEDs folgen, wenn das Mapping `[[outputs]]` hat.

## 9a. Controller einstecken (Hercules DJControl Starlight)

Das Mapping ist aus der Referenz des Hercules-Supports gebaut und noch **nicht am Gerät
geprüft** (`verified = false`). Mit dem MIDI-Monitor abgleichen; was abweicht, melden.
Unter Windows, macOS und Linux jeweils:

- [ ] **Einstecken bei laufendem CrateDeck:** nach höchstens 2 s Statuszeile
  „Hercules DJControl Starlight erkannt – Mapping geladen“; Einstellungen → MIDI zeigt Gerät,
  Mapping und den Hinweis „noch nicht am Gerät geprüft“. Ohne Anlernen funktionieren die Regler.
- [ ] **Werte abfragen:** Fader und Regler irgendwo lassen, einstecken – CrateDeck kennt die
  Stellungen sofort (Soft Takeover greift nicht bei den ersten Bewegungen ins Leere).
- [ ] **Jedes Bedienelement einmal** (Tabelle in docs/controllers/hercules-djcontrol-starlight.md):
  Play, Cue, Sync, Lautstärke, Pitch (14-Bit, Richtung prüfen), Bass, Filter, Crossfader,
  PFL; Jog oben (Scratch), Jog am Rand (Bend); Shift + Play (Stutter), Shift + Cue (zum
  Anfang), Shift + Sync (Sync-Master), Shift + Jog (Spulen), Shift + Filter/Bass (FX 1/2).
- [ ] **Pad-Modi am Gerät:** Hot Cue, Loop, FX, Sampler wählen und Pads drücken – die Pad-Anzeige
  im Deck springt auf den Modus; Shift + Hot-Cue-Pad entfernt den Cue; Sampler Deck B = Slots 5–8.
- [ ] **Master- und Kopfhörer-Regler:** mit dem MIDI-Monitor die CC-Nummern ablesen und als
  `ignore`-Zuordnung in eine eigene Kopie des Mappings eintragen (und melden).
- [ ] **Zu prüfen laut Referenz:** Status der Sync-Leader-LED (0x93/0x94 oder 0x94/0x95),
  Beschriftung von Kanal 3 („Volume Deck A“ meint Deck B), ob andere LED-Werte andere Farben
  geben (Hot Cue 0x7E).
- [ ] **Beleuchtung** (Einstellungen → MIDI): *Gerät* = eigene Lichtshow; *Pegel* = Sockel zeigt
  den Pegel des Decks, Lichtshow aus; *aus* = dunkel. Beim Beenden/Trennen ist die Lichtshow
  des Geräts wieder an.
- [ ] **LEDs:** Play/Cue/Sync/PFL folgen dem Zustand, Play blinkt in der Pause; Pads
  leuchten im Hot-Cue-Modus nur auf gesetzten Cues. Beim Beenden gehen alle aus.
- [ ] **Soft Takeover:** Lautstärke am Bildschirm ändern – der Fader am Gerät wirkt erst,
  wenn er den Wert erreicht.
- [ ] **Master- und Kopfhörer-Regler** am Gerät: CrateDecks Master bleibt unverändert.
- [ ] **Audio-Angebot:** „Eingebaute Soundkarte verwenden?“ → Ja: Master aus den
  Lautsprechern, Kopfhörer am Kopfhörerausgang (sonst Kanäle notieren und melden).
- [ ] **Abziehen während der Wiedergabe:** nichts hängt, Statuszeile meldet es;
  Einstecken verbindet neu, LEDs stimmen wieder.
- [ ] **Vorhören ohne Kopfhörer-Ausgang:** Hinweis „Kein Kopfhörer-Ausgang eingestellt“.
- [ ] **MIDI-Monitor:** „Aufnahme speichern …“ beim einmaligen Bedienen aller Elemente;
  Datei als `tests/midi/hercules-djcontrol-starlight.rec` beisteuern.
- [ ] **Altes Mapping** (`midi/mapping.toml` aus 0.5) lädt und funktioniert unverändert.

## 9b. Controller: Pioneer DDJ-FLX4 (ungeprüft)

Mapping aus der offiziellen AlphaTheta-Liste (Link in docs/controllers/herstellerquellen.md),
`verified = false`, in den Einstellungen mit dem Hinweis „Rückmeldung erwünscht“. Wer das
Gerät hat: bitte durchgehen und die Aufnahme des MIDI-Monitors beisteuern.

- [ ] **Einstecken:** Gerät erkannt, Mapping geladen, Hinweis „noch nicht am Gerät geprüft“.
- [ ] **Deck:** Play, Cue, Beat Sync (kurz: Sync, lang: aus, Shift: Master), IN/OUT, 4 BEAT,
  Cue/Loop Call (Beat Jump; Shift: Loop halbieren/verdoppeln), Jog (Vinyl an/aus am
  Gerät: Scratch oder Bend, Rand: Bend, Shift: Spulen), Tempo-Fader (**Richtung prüfen**).
- [ ] **Mixer:** Trim, EQ, CFX (Filter), Kanalfader, Crossfader, CUE; Master-, Kopfhörer-
  und Mix-Regler bleiben ohne Wirkung in CrateDeck.
- [ ] **Pads:** Hot Cue, Pad FX 1, Beat Jump, Sampler, Beat Loop und Key Shift (die beiden
  letzten über Shift + Modus-Taste am Gerät) – die Pad-Anzeige folgt dem Modus; Pad-Lichter
  und Modus-Tasten leuchten.
- [ ] **Browse/Load:** Drehen, Load links/rechts; Kanal-Pegelanzeige am Gerät.
- [ ] **Nicht belegt** (siehe Kommentar in `mappings/pioneer-ddj-flx4.toml`): Beat-FX-Bereich,
  Keyboard- und Pad-FX-2-Modus, Mic, Smart CFX/Fader. Keep-Alive-SysEx: nur melden, falls
  das Gerät nach einiger Zeit nicht mehr antwortet.

## 9c. HID-Controller (Traktor Kontrol S2/S4 MK3 und andere, ungeprüft)

Voraussetzung: ein HID-Controller, die Mixxx-Mappings (*Einstellungen → MIDI → Mappings aus Mixxx laden …* oder die
`*.hid.xml` samt Skripten in den Ordner `hid/` des Einstellungsordners). Siehe `docs/hid.md`.

- [ ] **Einstecken:** Nach höchstens 2 s erscheint das Gerät unter *Einstellungen → MIDI → HID-Controller* mit dem
  Mapping und „● läuft“; die Report-Zähler steigen beim Bewegen von Reglern.
- [ ] **Rechte:** Linux: ohne Regeldatei „keine Berechtigung“ mit dem Befehl; nach `70-cratedeck-hid.rules` und
  Aus-/Einstecken läuft das Gerät. macOS: falls das System nach „Eingabeüberwachung“ fragt, erlauben und neu einstecken.
- [ ] **Abziehen und wieder einstecken** ohne Neustart: „getrennt“, dann wieder „läuft“.
- [ ] **Jog (S2/S4 MK3):** Auflegen und Drehen scratcht gleichmäßig (kein Ruckeln, auch bei schnellem Drehen), Loslassen
  setzt das Deck zurück; Drehen ohne Auflegen ist Pitch-Bend.
- [ ] **Pads, Tasten, Regler:** Hot Cues, Loops, Sync, Cue/Play, Fader und Drehregler wirken wie im Mixxx-Handbuch des Geräts.
- [ ] **LEDs:** Play-, Cue-, Sync- und Pad-LEDs folgen dem Zustand der Decks.
- [ ] **Displays** (S4 MK3, Z1 …) bleiben dunkel – das ist so vorgesehen (nicht unterstützt).
- [ ] **Aufnahme schicken:** „● Reports aufnehmen“, ein paar Sekunden Jog, Regler und Tasten bewegen, „■ Aufnahme
  beenden“; die Datei unter `hid-recordings/` im Einstellungsordner per Issue schicken (Gerät, Betriebssystem,
  was bedient wurde). Daraus wird ein Test.

## 10. DVS (Timecode)

- [ ] **Einstellungen → Timecode, Eingang und Kanäle wählen, VINYL an:**
  Vorwärts, rückwärts und Scratchen folgen der Platte; Nadel heben stoppt.
- [ ] **Einen Timecode-Kanal auf „aus“ stellen und neu starten:** Die
  Einstellung bleibt erhalten.

## 10a. Live-Eingang und Mikrofon

Voraussetzung: Audio-Interface mit Eingängen. *Einstellungen → Timecode*: Gerät wählen,
„Timecode lesen“ einschalten, Mikrofon-Eingang wählen. Siehe `docs/live-input.md`.

- [ ] **Ohne Eingangsgerät:** Die Tasten LIVE und MIC sind abgeschaltet (grau), ein Klick auf
  LIVE zeigt den Hinweis.
- [ ] **Mikrofon + Talkover:** MIC und TALK einschalten, ins Mikrofon sprechen. Die Stimme
  liegt auf dem Master (Pegelanzeige), die Musik wird um die eingestellte Absenkung leiser und
  kommt nach dem Sprechen sanft zurück. Schwelle, Einsatz und Ausklingen verändern das hörbar.
  „Mikrofon auch auf den Kopfhörer“ aus: die Stimme ist im Kopfhörer nicht zu hören.
  Aufnahme und Senden enthalten die Stimme.
- [ ] **Plattenspieler mit normaler Platte als Live-Deck:** Plattenspieler an einen Eingang
  (Phono/Line beachten), LIVE am Deck. Das Signal ist hörbar, Pegel- und CLIP-Anzeige stimmen,
  nach wenigen Sekunden erscheint das Tempo (Vergleich mit dem Pitch des Plattenspielers,
  ±0,5 BPM), die vier Beat-Punkte laufen im Takt.
- [ ] **Live-Deck als Sync-Master:** SYNC MASTER am Live-Deck, ein Track-Deck mit SYNC folgt
  dem Tempo und liegt hörbar auf dem Beat (Pitch am Plattenspieler ändern: der Track folgt
  nach einigen Sekunden). MIDI Clock bzw. Link übernehmen das Live-Tempo. Das Live-Deck selbst
  folgt nie.
- [ ] **Verzögerung:** Die angezeigte Verzögerung passt zum Höreindruck; „Monitor direkt“
  verkürzt sie ohne Knacksen (sonst wieder ausschalten und notieren).
- [ ] **Mischen:** EQ, Filter, Kanal-FX, PFL und Crossfader wirken auf das Live-Deck.

## 10b. Timecode, absoluter Modus

Voraussetzung: echte Control-Vinyl (Serato, Traktor MK1/MK2 oder MixVibes) – hier prüfen wir
auch, ob die Formatwerte (Registerbreite, Startwert, Länge, Lage des Amplitudenschritts im
Träger) zur echten Platte passen.

- [ ] **Modus Absolut, Nadel an drei Stellen aufsetzen** (Anfang, Mitte, kurz vor dem Ende):
  Das Deck springt auf die passende Trackposition (Anzeige „Position“ im Timecode-Tab ≈
  Position auf der Platte), die Qualitätsanzeige wird nach etwa 0,1 s grün.
- [ ] **Vorwärts, rückwärts, Scratchen:** Die Position bleibt synchron, kein Springen.
- [ ] **Nadel heben und woanders aufsetzen:** Die Position wird neu gelesen und das Deck folgt.
- [ ] **Umschalten Absolut → Relativ → Absolut während des Spielens:** Absolut → Relativ lässt
  das Deck nicht springen; Relativ → Absolut springt erst, wenn eine gültige Position gelesen ist.
- [ ] **Modus Intern:** Die Platte wird ignoriert, das Deck läuft normal.
- [ ] **Modus speichern:** Modus je Deck umstellen, CrateDeck beenden und neu starten: Die Modi sind wieder da.
  Ohne Timecode-Signal beim Start läuft das Deck intern („wartet auf Signal“) und nimmt den gespeicherten Modus an,
  sobald die Platte läuft.
- [ ] **Plattenende:** Ab 30 s vor dem Ende erscheint „Plattenende in n s“ (rot), am Ende
  schaltet das Deck selbst auf Relativ und meldet es.
- [ ] **Staub/Kratzer, falsche Kabelung:** Kurze Störungen führen nicht zu Sprüngen; das
  X/Y-Scope zeigt bei richtiger Kabelung einen runden Kreis.
- [ ] **Alle drei Formate** (1 kHz, 2 kHz MK1/MK2, 1,3 kHz) mit der jeweils echten Platte;
  Abweichungen (keine Position trotz gutem Signal) notieren – dann stimmen Startwert oder
  Lage des Amplitudenschritts nicht und die Formatwerte in `timecode_abs.rs` brauchen Korrektur.

## 11. Aufnahme

- [ ] **REC (Strg+R), 1 Minute mixen, stoppen:** Die WAV/FLAC-Datei spielt
  ohne Lücken und enthält Decks und Sampler.

## 11a. Live senden (Icecast / Shoutcast)

Testserver unter Linux (Paket `icecast2` oder ein Docker-Image), siehe
[broadcast.md](broadcast.md#setting-up-a-test-server). Mountpoint `/live`.

- [ ] **Profil anlegen** (Ogg Opus 128 kbit/s), „Verbindung testen“ → „Verbindung klappt“.
- [ ] **ON AIR:** Status „auf Sendung“, in VLC die Stream-Adresse hören – ohne
  Aussetzer, Pegel wie der Master.
- [ ] **Titel:** zwei Tracks mischen – der Titel wechselt erst, wenn der neue 10 s führt;
  kurzes Vorhören ändert nichts. Automix: Titel wechselt mit dem Übergang.
- [ ] **MP3** (Icecast) und **Shoutcast v1** (Port + 1): hören, Titelanzeige prüfen.
- [ ] **TLS:** Icecast hinter HTTPS mit gültigem Zertifikat.
- [ ] **Netzabbruch:** WLAN 10 s aus – Anzeige „Verbindung getrennt – neuer Versuch in …“,
  Wiedergabe und Aufnahme laufen weiter, danach wieder auf Sendung.
- [ ] **Falsches Passwort / belegter Mountpoint:** verständliche Meldung.
- [ ] **Passwort** liegt im Schlüsselbund, nicht in `config.toml`; ohne Schlüsselbund wird gefragt.
- [ ] **Aufnehmen und Senden gleichzeitig**, „Beim Senden auch aufnehmen“.
- [ ] **Dauerlauf:** eine Stunde Automix auf Sendung (Opus an Icecast, MP3 an Shoutcast),
  keine Abbrüche, Titel wechseln richtig.

## 11b. Sandbox

- [ ] **Mit Kopfhörer:** SANDBOX an – auf dem Master ändert sich nichts, auch bei
  Springen, Loops, Fader, EQ, FX und Laden eines anderen Tracks; Kopfhörer folgt.
- [ ] CUE/MST mischt Sandbox und echten Master; Ein-/Ausschalten ohne Klick.
- [ ] **Verlassen:** Regler und Decks zeigen wieder den echten Zustand, Tracks im Takt am
  richtigen Platz; MIDI-Fader wirken erst, wenn sie den Wert erreichen (Soft Takeover).
- [ ] Hot Cue in der Sandbox setzen, verlassen: Abfrage; „Behalten“ bzw. „Verwerfen“.
- [ ] Aufnahme und Sendung enthalten nur den echten Master.
- [ ] **Live-Deck und Mikrofon:** Mit laufendem Live-Deck (Plattenspieler am Eingang) und Mikrofon mit Talkover
  die SANDBOX ein- und ausschalten: Auf dem Master (zweiter Kopfhörer / Aufnahme) bleibt das Eingangssignal
  durchgehend hörbar, die Talkover-Absenkung wirkt weiter; im Kopfhörer ist das Live-Deck in der Sandbox zu hören.
- [ ] **Automix in der Sandbox:** Automix läuft, Sandbox länger als der Rest des Tracks
  anlassen – der Übergang kommt zur geplanten Zeit, der Master wird nie still; Sendungstitel
  folgen dem echten Master. Ein vor der Sandbox gesetzter Mix Point Link feuert weiter.
- [ ] **Rechenzeit:** `cargo test --release -p core-audio --lib sandbox_cost -- --ignored --nocapture`
  (Entwicklungsrechner, 4 Decks mit HQ-Keylock: 4,9 % eines Kerns ohne, 9,7 % mit
  Sandbox). Auf schwachen Rechnern mit 4 Decks und Stems prüfen, dass keine
  Dropouts entstehen.

## 11c. AirPlay

Siehe [airplay.md](airplay.md). Testlautsprecher: echter AirPlay-1-Lautsprecher
oder `shairport-sync -a Test` auf einem Linux-Rechner im selben Netz.

- [ ] **Ein Lautsprecher:** erscheint in der Liste, Häkchen setzen – Ton nach etwa 2 s,
  Kopfleiste zeigt „AirPlay: 1 Lautsprecher · ca. 2,x s Verzögerung“, Kopfhörer ohne Verzögerung.
- [ ] **Zwei Lautsprecher:** spielen im Gleichlauf (kein Echo), Lautstärke einzeln regelbar.
- [ ] **Nur AirPlay:** Master schweigt auf der Soundkarte, Kopfhörer läuft; „Kein Audiogerät“ geht.
- [ ] **Verschlüsselung (`et=1`):** ein echter Lautsprecher, der Verschlüsselung verlangt (z. B. AirPort Express), spielt mit rsa 0.10 weiter. `shairport-sync` arbeitet unverschlüsselt und kann das nicht prüfen.
- [ ] **WLAN-Abbruch (10 s):** Meldung in der Statuszeile, danach wieder verbunden, Musik läuft weiter.
- [ ] **Passwort:** Abfrage, falsches Passwort gibt klare Meldung, richtiges liegt im Schlüsselbund.
- [ ] **AirPlay-2-Gerät** (HomePod): als „nicht unterstützt (nur AirPlay 2)“ markiert.
- [ ] **Titel** auf dem Lautsprecher (falls angezeigt) wechseln mit der Verzögerung.
- [ ] **Automix 1 Stunde** auf AirPlay: keine Aussetzer, Verzögerung bleibt stabil.
- [ ] Das Ganze unter **Windows** (Firewall-Abfrage), **macOS** und **Linux**.

### 11c-2. Sonos und DLNA (Netzwerk-Lautsprecher)

Siehe [network-speakers.md](network-speakers.md). Nötig: eine echte Sonos (René), möglichst zwei Räume; wenn vorhanden
ein DLNA-Gerät (AV-Receiver, Smart-TV). Bisher nur gegen die nachgebaute Sonos getestet.

- [ ] **Ein Raum:** *Einstellungen → Audio → Netzwerk-Lautsprecher*: die Sonos erscheint **einmal** mit „Sonos“ (auch wenn sie
  sich als AirPlay-Gerät meldet). Häkchen: Ton nach einigen Sekunden, Kopfleiste „Netzwerk: 1 Lautsprecher · ca. 6 s
  Verzögerung“, Kopfhörer ohne Verzögerung.
- [ ] **Windows-Firewall:** beim ersten Start fragt Windows; nach „Erlauben“ spielt es. Ohne Erlauben: Meldung „Stream nicht
  gefunden (Firewall?)“ (UPnP-Fehler 716) statt Stille ohne Hinweis.
- [ ] **Eine Gruppe** (zwei Räume in der Sonos-App gruppieren): eine Zeile mit den Räumen darunter, Ton in beiden Räumen im
  Gleichlauf, Lautstärke je Raum einzeln regelbar. Gruppe auflösen: die Liste folgt nach ~10 s.
- [ ] **Lautstärke** aus CrateDeck ändert die Lautstärke der Sonos (auch in der Sonos-App sichtbar).
- [ ] **Titel in der Sonos-App:** zeigt den Titel des hörbar führenden Tracks (ICY), wechselt mit Automix.
- [ ] **Eine Stunde Automix:** keine Aussetzer, Verzögerung bleibt stabil.
- [ ] **WLAN kurz trennen** (Sonos oder Rechner, 10–20 s): Statuszeile „gestoppt“/Fehler, danach spielt es von selbst wieder.
- [ ] **Nur Netzwerk:** Soundkarte schweigt, Kopfhörer läuft; Häkchen weg: Soundkarte spielt wieder.
- [ ] **Sandbox an:** der Master (und damit Sonos) läuft unverändert weiter.
- [ ] **Netzwerk-Monitor:** zeigt die TXT-Einträge der Sonos als AirPlay-Gerät (falls sie sich so meldet) und ihre
  UPnP-Beschreibung; „Kopieren“ funktioniert. Das Ergebnis (insbesondere `et`, `cn`, `sf`/`flags`, `am`) an den
  Fehlerbericht hängen: Daraus lässt sich ablesen, warum CrateDeck sie als „nur AirPlay 2“ einstuft.
- [ ] **„AirPlay 1 trotzdem versuchen“** bei einem Gerät, das „nur AirPlay 2“ meldet (HomePod, neuere Sonos): Das Ergebnis
  (spielt / Aussetzer / abgelehnt) notieren.
- [ ] **DLNA-Gerät** (falls vorhanden): erscheint als „DLNA“, spielt den Stream (Plain-`http://`), Lautstärke und Stopp gehen.
- [ ] Unter **macOS** und **Linux** (Firewall des Systems; mehrere Netzwerkkarten: die richtige wird benutzt).

## 11d. Sync: MIDI Clock und Ableton Link

Siehe [sync.md](sync.md).

**MIDI Clock** (gegen einen Drumcomputer oder ein Software-Instrument mit Clock-Empfang):

- [ ] **Ausgang wählen** (Einstellungen → Sync), CLK in der Kopfleiste zeigt das Tempo des Masters.
- [ ] **Tempo:** das Gerät läuft im Tempo des Master-Decks (120 BPM = 20,8 ms zwischen den Impulsen).
- [ ] **Start auf dem Takt:** Master-Deck starten – das Gerät startet auf dem nächsten Taktanfang, hörbar im Takt.
- [ ] **Stopp:** Deck anhalten – das Gerät hält an.
- [ ] **Pitch-Fader und Tempo-Marker im Track:** das Gerät folgt ohne Sprung in der Phase.
- [ ] **Latenz-Ausgleich:** mit dem Schieberegler (auch negativ) das Gerät hörbar mit dem Master zur Deckung bringen.
- [ ] **Sandbox:** in der Sandbox mit anderem Deck spielen – die Clock bleibt beim echten Master.
- [ ] **Mehrere Ausgänge**, auch der eines Controllers; Ausgang abziehen und wieder anstecken.
- [ ] **Eine Stunde Automix:** Gerät und Master laufen nicht auseinander.
- [ ] Unter Windows, macOS und Linux.
- [ ] **Jitter, auf jedem System in Release, von Hand:** `cargo test --release midi_clock_jitter -- --ignored --nocapture`
  (die normalen Tests prüfen keine Wanduhrzeit). Die Zeile ausgeben lassen und in `docs/sync.md` (Tabelle „Measured“)
  eintragen: Windows 11 (Entwicklungsrechner): Mittel 0,002–0,018 ms, 99 % unter 0,022 ms, schlimmster Wert 0,6–1,8 ms.
  **macOS und Linux stehen noch aus** – auf macOS besonders auf Mittel und 99 %-Wert achten (Echtzeit-Richtlinie,
  App Nap): Liegt das Mittel über ~1 ms, stimmt die Richtlinie nicht. Die Meldung „keine hohe Thread-Priorität möglich“
  im Log (Linux ohne Rechte) ist eine Warnung, kein Fehler. Danach mit einem MIDI-Monitor/Interface mit Zeitstempel auf
  Ankunft prüfen.
- [ ] **macOS, App Nap:** Clock läuft, CrateDeck im Hintergrund oder abgedunkelter Bildschirm 5 Minuten: Das Tempo am
  Drumcomputer bleibt stabil (kein Wackeln, keine Aussetzer).

**Ableton Link** (siehe sync.md). Mit Ableton Live oder der kostenlosen **LinkHut** bzw. einer Link-App auf dem Handy
im selben WLAN. „App“ = CrateDeck; „Master“ = ein Deck mit Beatgrid spielt. Die Punkte entsprechen
`third_party/link/TEST-PLAN.md`:

- [ ] **Beide Rollen im Takt:** Deck **ohne** SYNC spielt → die andere App läuft im Tempo und Takt von CrateDeck;
  Deck **mit** SYNC (andere in der Sitzung) → CrateDeck läuft im Tempo und Takt der anderen App.
- [ ] **TEMPO-1:** Tempo in der anderen App ändern → CrateDeck (Deck mit SYNC) folgt; Tempo am Pitch-Fader eines Decks
  ohne SYNC ändern → die andere App folgt; beide bleiben im Takt. *Bekannte Lücke:* ohne spielendes Master-Deck gibt es
  keinen Tempo-Regler in CrateDeck.
- [ ] **TEMPO-2:** Link einschalten, wenn die andere App schon läuft (130 BPM) → CrateDeck übernimmt 130, die Sitzung
  bleibt bei 130 („Beitreten kapert das Tempo nicht“).
- [ ] **TEMPO-3:** Neuen Track laden, während verbunden → das Sitzungs-Tempo ändert sich nicht.
- [ ] **TEMPO-4:** Tempo der anderen App auf 20 und auf 999 BPM → CrateDeck meldet, dass der Pitch-Bereich nicht reicht
  (kein Wechsel auf ein Vielfaches). *Bekannte Lücke.*
- [ ] **TEMPO-5:** Link ein-/ausschalten, ohne dass eine Sitzung da ist → das Tempo des Decks ändert sich nicht.
- [ ] **BEATTIME-1:** Link ein-/ausschalten bei laufender Wiedergabe → kein Sprung, kein Knacken.
- [ ] **BEATTIME-2:** Andere App tritt der Sitzung bei, während CrateDeck spielt → kein Sprung in CrateDeck.
- [ ] **STARTSTOPSTATE-1:** „Start/Stop teilen“ an, andere App startet → das erste geladene Deck startet auf dem
  nächsten Takt; Stopp → das Master-Deck hält an.
- [ ] **STARTSTOPSTATE-2:** Andere App läuft, CrateDeck tritt bei → CrateDeck spielt nicht; Play am Master-Deck →
  Sitzung läuft mit; Stopp in CrateDeck → beide stoppen.
- [ ] **AUDIOENGINE-1:** Audioausgang auf den Eingang führen (oder Loopback), kurzes Klick-Sample auf den Beats in
  CrateDeck und den Puls der anderen App aufnehmen → Abstand unter 3 ms; sonst „Latenz-Ausgleich“ (Sync-Tab)
  einstellen.
- [ ] **WLAN kurz trennen** (10 s) und wieder verbinden: die Teilnehmerzahl springt auf 0 und zurück, kein Absturz.
- [ ] **Sandbox:** in der Sandbox ein anderes Deck spielen – Link sieht weiter den echten Master.
- [ ] Unter Windows, macOS und Linux.

## 12. Sprachen

- [ ] **Ansicht → Sprache → English:** Alle Menüs, Tooltips und Meldungen sind
  englisch, auch Automix, Sampler und Absturzhinweis.
- [ ] **Zurück auf Deutsch bzw. „Systemsprache“:** wirkt sofort.

## 13. MCP (KI-Assistenten)

- [ ] **Einstellungen → MCP aktivieren, Client verbinden:** `get_status` zeigt
  vier Decks und `deck_count`.
- [ ] **`search_library` → `load_track` → `deck_control` play:** Der Track
  läuft.
- [ ] **`automix_queue_add` mit Playlist, `automix_start`, `automix_status`:**
  Die Werte stimmen mit der Anzeige überein.
- [ ] **`sampler_load` mit einem Dateipfad statt einer Track-ID:** wird
  abgelehnt.

## 13a. Stand vor dem ersten Release

Gebaut und getestet wurde bisher **unter Windows**; macOS und Linux baut die CI (Ergebnis: GitHub Actions des
Release-Commits ansehen), gestartet wurde dort nichts von Hand. Ein echtes Gerät war nie angeschlossen: Alles, was
Hardware berührt, ist **nur synthetisch** getestet (Signalgeneratoren, aufgezeichnete oder erzeugte Nachrichten, eine
stumme Ersatzausgabe). Diese Liste ist die Arbeitsliste für die Hardware-Tests vor dem Tag; abgehakt wird in den
genannten Abschnitten dieser Datei.

| Teil | Wie bisher getestet | Was nötig ist | Abschnitt |
|---|---|---|---|
| Audioausgabe, Latenz, Knackfreiheit (WASAPI/ASIO, CoreAudio, ALSA/JACK) | stumme Ersatzausgabe, Echtzeit-Allokationstest | Rechner je System mit Audio-Interface, Kopfhörer; 10 min Dauerlauf mit vier Decks | 1 |
| MIDI-Controller (Starlight, DDJ-FLX4, eigene Mappings) | aufgezeichnete Nachrichten, Gegenprobe gegen Mixxx-Skripte | die echten Geräte | 9, 9a, 9b |
| Mixxx-Mappings importieren und laufen lassen | Probelauf ohne Gerät (Mixxx `main`), Download-Teil nur gegen Testdaten | Internet (GitHub), ein Controller mit Mixxx-Mapping | 9 |
| HID-Controller (Traktor Kontrol S2/S3/S4, Z1, F1, MX2, …) | synthetische Reports (Jog mit Zählerüberlauf), Probelauf über 18 Mappings | ein Traktor Kontrol S2 oder S4 MK3 (besser mehrere), Windows, macOS und Linux (Rechte!) | 9c |
| Timecode, relativ (1 kHz, 2 kHz, 1,3 kHz) | Signalgenerator | Plattenspieler, Control-Vinyl, Audio-Interface mit Phono/Line | 10 |
| Timecode, absolut | Signalgenerator mit den Formatwerten aus öffentlichen Beschreibungen; **nicht gegen echte Platten geprüft** (Startwert, Länge, Lage des Amplitudenschritts) | echte Control-Vinyl **je Format** (Serato, Traktor MK1 und MK2, MixVibes), Aufsetzen an drei Stellen, Plattenende | 10b |
| Live-Eingang als Deck, Beat-Tracker | Klick-Folgen (124 BPM, Tempowechsel), Pufferlogik | Plattenspieler mit normaler Platte, CDJ oder Synthesizer am Line-Eingang; Verzögerung hörbar prüfen | 10a |
| Mikrofon, Talkover | Signaltests, Master-Vergleich | ein Mikrofon am Interface (Phantomspeisung beachten) | 10a |
| Live-Eingang und Mikrofon in der Sandbox | Bit-Vergleich des Masters mit und ohne Sandbox, Allokationstest | alles aus 10a, dabei die Sandbox ein- und ausschalten: Publikum (Master) hört durchgehend dasselbe | 10a, 11b |
| Aufnahme/Senden mit Live-Quellen | – (nur Master-Tap) | Aufnahme und Icecast-Test mit Mikrofon und Live-Deck | 11, 11a |
| MIDI Clock | Zeittests der Planung, Jitter gemessen | Drumcomputer/Synthesizer mit MIDI-Eingang | 11d |
| Ableton Link | gebaut aus dem Link-Quelltext, Adaptertests | eine zweite Link-App (Ableton Live, Traktor, …) im selben Netz, je System | 11d |
| AirPlay | Protokolltests, Gegenstelle simuliert | echte AirPlay-1-Lautsprecher (mehrere, mit und ohne Passwort) | 11c |
| Sonos, DLNA (UPnP) | nachgebaute Sonos (Suche, SOAP, Stream, Titel, Neustart), Merge der Liste | eine echte Sonos (ein Raum, eine Gruppe), Windows-Firewall, möglichst ein DLNA-Gerät | 11c-2 |
| Icecast/Shoutcast | Server simuliert | ein Icecast-Server (und möglichst Shoutcast) | 11a |
| KI-Stems (HTDemucs) und DSP-Rückfall | Modell-Download-Logik, Rückfall | Download des Modells, Laufzeit auf schwächerem Rechner | 4 |
| Pakete: Windows-Installer, macOS-App, Linux-Tarball und AppImage | CI baut sie | Start auf je einem sauberen Rechner; macOS: Signierung/Notarisierung, „Eingabeüberwachung“; Linux: AppImage auf mindestens zwei Distributionen, udev-Regel | – (README, Release-Seite) |

**Reihenfolge-Vorschlag:** (1) ein Rechner je System: Start, Audio, Pakete; (2) Controller (MIDI, dann HID); (3)
Plattenspieler: Live-Deck, danach Timecode relativ und absolut; (4) Mikrofon und Sandbox; (5) Netz: Link, AirPlay,
Icecast. Ergebnisse und Auffälligkeiten als Issues melden (Vorlage „Controller mapping“ bzw. „Bug“); fehlgeschlagene
Teile aus der Tabelle streichen oder im README als „ungeprüft“ lassen, nicht stillschweigend ausliefern.

## 14. Abschluss

- [ ] **Speicher:** 30 Minuten Automix mit Stems und Sampler. Im
  Task-Manager steigt der Speicher nicht stetig an.
- [ ] **Beenden während der Aufnahme:** Die Datei ist vollständig.
- [ ] **Neustart:** Zoom, Sprache, Anzahl Decks und Automix-Liste sind
  wie vorher.
