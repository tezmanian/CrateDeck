//! MCP tool definitions and their execution on the GUI thread.

use core_audio::color_fx::ChannelFx;
use core_audio::dsp::{db_to_gain, gain_to_db, trim_gain_to_knob, trim_knob_to_gain, EqModel};
use core_audio::fx::FxKind;
use core_audio::{Command, NUM_DECKS, NUM_FX_UNITS};
use eframe::egui;
use library::{SortColumn, Source, Track, TrackId};
use serde_json::{json, Value};

use crate::app::CrateDeckApp;
use crate::shortcuts::deck_letter;

fn deck_prop() -> Value {
    json!({"description": "Deck: \"A\"–\"D\" oder Index 0–3 (C/D nur bei 4 Decks)",
           "oneOf": [{"type": "string", "enum": ["A", "B", "C", "D"]},
                     {"type": "integer", "minimum": 0, "maximum": 3}]})
}

/// "A"–"D" (also "a"), index 0–3 as number; the old strings "1"/"2" still
/// mean A/B.
fn parse_deck(v: &Value) -> Option<usize> {
    if let Some(n) = v.as_u64() {
        return (n < NUM_DECKS as u64).then_some(n as usize);
    }
    let s = v.as_str()?.trim().to_ascii_uppercase();
    match s.as_str() {
        "A" | "1" => Some(0),
        "B" | "2" => Some(1),
        "C" | "3" => Some(2),
        "D" | "4" => Some(3),
        _ => None,
    }
    .filter(|&d| d < NUM_DECKS)
}

fn tool(name: &str, title: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {"type": "object", "properties": props, "required": required}
    })
}

/// The tool list for `tools/list`.
pub fn definitions() -> Vec<Value> {
    let fx_names: Vec<&str> = FxKind::ALL.iter().map(|k| k.name()).collect();
    let channel_fx_ids: Vec<&str> = ChannelFx::ALL.iter().map(|k| k.id()).collect();
    vec![
        tool("get_status", "Status", "Aktueller Zustand: geladene Tracks, Position, BPM, Tonart, Sync, Loops, Hot Cues, Mixer, Effekte, Aufnahme.", json!({}), &[]),
        tool("search_library", "Bibliothek durchsuchen",
            "Sucht in der Sammlung. Freie Wörter müssen in Titel, Artist, Album, Genre, Tonart, Kommentar oder Dateiname vorkommen; dazu Feldfilter: title:, artist:, album:, genre:, comment:, file: (Text), bpm:120-128 / bpm:>=124, key:8A (key:8A~ = harmonisch passend), rating:>=4, year:2020-2024, played:0, duration:>300, added:<30d, lastplayed:>90d (h, d, w, m, y), stems:ki|dsp|yes|no, missing:yes, offline:yes, vocals:intro (Intro ohne Gesang) / vocals:none / vocals:yes (nur mit Stems), \"deep house\" für Leerzeichen, Minus schließt aus (-artist:xyz). Liefert Track-IDs für load_track.",
            json!({
                "query": {"type": "string", "description": "Suchtext mit Feldfiltern, leer = alle"},
                "sort": {"type": "string", "enum": ["title", "artist", "album", "bpm", "key", "duration", "genre", "added", "plays", "year", "rating", "last_played"]},
                "descending": {"type": "boolean"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500, "default": 25}
            }), &[]),
        tool("list_playlists", "Playlists, Crates und Smart Playlists", "Listet alle Playlists, Crates und Smart Playlists (mit ihren Regeln in der Suchsyntax) mit ID, Ordner und Anzahl der Tracks. Nur lesen.", json!({}), &[]),
        tool("get_playlist", "Playlist anzeigen", "Tracks einer Playlist, Crate oder Smart Playlist (oder des Verlaufs mit playlist_id = \"history\").",
            json!({"playlist_id": {"description": "ID aus list_playlists oder \"history\""}}), &["playlist_id"]),
        tool("load_track", "Track laden", "Lädt einen Track aus der Bibliothek auf ein Deck (nicht möglich, solange das Deck spielt). Laden und Analyse laufen im Hintergrund; danach get_status prüfen.",
            json!({"deck": deck_prop(), "track_id": {"type": "integer"}}), &["deck", "track_id"]),
        tool("deck_control", "Deck steuern", "Transport und Schalter eines Decks.",
            json!({"deck": deck_prop(), "action": {"type": "string", "enum": [
                "play", "pause", "toggle_play", "cue", "sync_on", "sync_off",
                "keylock_on", "keylock_off", "pfl_on", "pfl_off", "vinyl_on", "vinyl_off", "eject",
                "slip_on", "slip_off", "reverse_on", "reverse_off", "brake", "spinback"]}}), &["deck", "action"]),
        tool("seek", "Springen", "Springt an eine Position (Sekunden).",
            json!({"deck": deck_prop(), "seconds": {"type": "number", "minimum": 0}}), &["deck", "seconds"]),
        tool("set_tempo", "Tempo", "Setzt das Tempo in Prozent (z. B. 2.5 = +2,5 %). Schaltet Sync dieses Decks aus.",
            json!({"deck": deck_prop(), "percent": {"type": "number", "minimum": -50, "maximum": 50}}), &["deck", "percent"]),
        tool("hot_cue", "Hot Cue", "Hot Cue 1–8 auslösen (setzt ihn, falls leer) oder löschen.",
            json!({"deck": deck_prop(), "number": {"type": "integer", "minimum": 1, "maximum": 8},
                   "action": {"type": "string", "enum": ["trigger", "delete"], "default": "trigger"}}), &["deck", "number"]),
        tool("loop", "Loop", "Auto-Loop (beats 1/32–32), Loop beenden, halbieren oder verdoppeln.",
            json!({"deck": deck_prop(), "action": {"type": "string", "enum": ["auto", "exit", "reloop", "halve", "double"]},
                   "beats": {"type": "number", "minimum": 0.03125, "maximum": 32}}), &["deck", "action"]),
        tool("beat_jump", "Beat Jump", "Springt um eine Anzahl Beats (negativ = zurück).",
            json!({"deck": deck_prop(), "beats": {"type": "number"}}), &["deck", "beats"]),
        tool("set_beatgrid", "Beatgrid korrigieren", "Korrigiert BPM und Beatgrid des geladenen Tracks und speichert es gesperrt in der Bibliothek. Bei variablem Raster (Tempo-Marker) wirkt alles auf den Abschnitt an der Abspielposition. downbeat_here: aktuelle Position wird zur 1 des Takts; nudge_ms: Raster um ms verschieben (value, z. B. -10); set_bpm: Tempo setzen (value), der Beat an der Abspielposition bleibt; double/halve: BPM ×2 / ÷2; add_marker: Tempo-Marker auf dem Beat an der Abspielposition; remove_marker: nächstgelegenen Marker löschen; simplify: konstantes Raster mit mittlerem Tempo; reset: zurück zur automatischen Analyse; reset_constant: konstantes Raster mit dem analysierten Tempo; lock: sperren (value 1) oder entsperren (value 0).",
            json!({"deck": deck_prop(), "action": {"type": "string", "enum": ["downbeat_here", "nudge_ms", "set_bpm", "double", "halve", "add_marker", "remove_marker", "simplify", "reset", "reset_constant", "lock"]},
                   "value": {"type": "number"}}), &["deck", "action"]),
        tool("set_channel", "Kanal einstellen", "Mixer-Kanal: Lautstärke-Fader 0–1, Gain in dB (±12), EQ in dB (−60 = Kill … +6), Filter −1 (Low-Pass) … 0 (aus) … 1 (High-Pass). Nur angegebene Werte werden geändert.",
            json!({"deck": deck_prop(),
                   "volume": {"type": "number", "minimum": 0, "maximum": 1},
                   "gain_db": {"type": "number", "minimum": -12, "maximum": 12},
                   "eq_low_db": {"type": "number", "minimum": -60, "maximum": 6},
                   "eq_mid_db": {"type": "number", "minimum": -60, "maximum": 6},
                   "eq_high_db": {"type": "number", "minimum": -60, "maximum": 6},
                   "filter": {"type": "number", "minimum": -1, "maximum": 1}}), &["deck"]),
        tool("set_master", "Master einstellen", "Crossfader −1 (A) … 1 (B), Master-Lautstärke 0–1.25, Crossfader-Kurve 0 (weich) … 1 (scharf), Kopfhörer-Mix 0 (Cue) … 1 (Master), Kopfhörer-Lautstärke 0–1.25, eq_model: EQ aller Kanäle (isolator = voller Kill pro Band, classic = DJ-Mixer-EQ +6 … −26 dB, two_band = nur Bass/Höhen), channel_fx: Effekt der Kanalregler für alle Kanäle (filter, dub_echo, space, noise, gate_crush, pitch – der Regler selbst ist \"filter\" in set_channel: −1 … 0 aus … +1).",
            json!({"crossfader": {"type": "number", "minimum": -1, "maximum": 1},
                   "channel_fx": {"type": "string", "enum": channel_fx_ids},
                   "eq_model": {"type": "string", "enum": ["isolator", "classic", "two_band"]},
                   "master_volume": {"type": "number", "minimum": 0, "maximum": 1.25},
                   "crossfader_curve": {"type": "number", "minimum": 0, "maximum": 1},
                   "headphone_mix": {"type": "number", "minimum": 0, "maximum": 1},
                   "headphone_volume": {"type": "number", "minimum": 0, "maximum": 1.25}}), &[]),
        tool("set_effect", "Effekt einstellen", "Effekt-Einheit 1 oder 2: an/aus, Typ, Dry/Wet, Parameter, Beat-Länge, zugewiesene Decks.",
            json!({"unit": {"type": "integer", "enum": [1, 2]},
                   "enabled": {"type": "boolean"},
                   "type": {"type": "string", "enum": fx_names},
                   "wet": {"type": "number", "minimum": 0, "maximum": 1},
                   "param": {"type": "number", "minimum": 0, "maximum": 1},
                   "beats": {"type": "number", "minimum": 0.0625, "maximum": 8},
                   "decks": {"type": "array", "items": deck_prop()}}), &["unit"]),
        tool("set_stems", "Stems", "Lautstärke der Stems eines Decks 0–1 (0 = stumm): vocals, drums, bass, melody. Acapella = nur vocals 1; Instrumental = vocals 0. Optional filter pro Stem −1 (Tiefpass) … 0 (aus) … +1 (Hochpass), z. B. {\"filter\": {\"vocals\": 0.5}}.",
            json!({"deck": deck_prop(),
                   "vocals": {"type": "number", "minimum": 0, "maximum": 1},
                   "drums": {"type": "number", "minimum": 0, "maximum": 1},
                   "bass": {"type": "number", "minimum": 0, "maximum": 1},
                   "melody": {"type": "number", "minimum": 0, "maximum": 1},
                   "filter": {"type": "object", "description": "Filter pro Stem −1 … +1 (0 = aus)",
                              "properties": {
                                  "vocals": {"type": "number", "minimum": -1, "maximum": 1},
                                  "drums": {"type": "number", "minimum": -1, "maximum": 1},
                                  "bass": {"type": "number", "minimum": -1, "maximum": 1},
                                  "melody": {"type": "number", "minimum": -1, "maximum": 1}}}}), &["deck"]),
        tool("set_key", "Key Shift / Key Sync", "Tonart eines Decks in Halbtönen verschieben (shift −12 … 12, unabhängig vom Tempo), an das andere Deck anpassen (sync: true, kleinste Verschiebung; Ziel aus den Einstellungen: harmonisch oder gleiche Tonart) oder zurücksetzen (reset: true). Antwort enthält analysierte und gespielte Tonart.",
            json!({"deck": deck_prop(),
                   "shift": {"type": "integer", "minimum": -12, "maximum": 12},
                   "sync": {"type": "boolean"},
                   "reset": {"type": "boolean"}}), &["deck"]),
        tool("sampler_status", "Sampler-Status", "Aktuelle Sampler-Bank mit 16 Slots: Name, Modus (one-shot/gate/loop), Sync, Beats, Lautstärke, geladen, läuft, wartet (Quantize).",
            json!({}), &[]),
        tool("sampler_trigger", "Sampler-Slot auslösen", "Startet Slot 1–16 (One-Shot spielt einmal, Loop startet bzw. stoppt beim zweiten Mal; Gate-Slots werden kurz angespielt und mit sampler_stop beendet).",
            json!({"slot": {"type": "integer", "minimum": 1, "maximum": 16}}), &["slot"]),
        tool("sampler_stop", "Sampler stoppen", "Stoppt einen Slot (slot 1–16) oder alle (ohne slot).",
            json!({"slot": {"type": "integer", "minimum": 1, "maximum": 16}}), &[]),
        tool("sampler_banks", "Sampler-Banken", "Liste aller Sampler-Banken mit Anzahl belegter Slots und der aktiven Bank. (Umbenennen und Löschen nur in der App.)",
            json!({}), &[]),
        tool("sampler_bank", "Sampler-Bank wechseln", "Wechselt zur Bank mit diesem Namen (legt sie an, falls es sie nicht gibt).",
            json!({"name": {"type": "string"}}), &["name"]),
        tool("sampler_record", "Sample aufnehmen", "Startet eine Sample-Aufnahme: source master | deck_a | deck_b | input, beats 1/2/4/8/16 im Tempo des Sync-Masters (0 = frei, endet mit stop: true), slot 1–16 (sonst nächster freier). Mit QUANT beginnt sie auf dem nächsten Beat.",
            json!({"source": {"type": "string", "enum": ["master", "deck_a", "deck_b", "input"]},
                   "beats": {"type": "number", "enum": [0, 1, 2, 4, 8, 16]},
                   "slot": {"type": "integer", "minimum": 1, "maximum": 16},
                   "stop": {"type": "boolean"}}), &[]),
        tool("sampler_load", "Sample aus der Bibliothek laden", "Legt einen Track aus der Bibliothek (track_id aus search_library) auf einen Sampler-Slot (höchstens 60 s). Beliebige Dateipfade sind nicht erlaubt.",
            json!({"slot": {"type": "integer", "minimum": 1, "maximum": 16}, "track_id": {"type": "integer"}}), &["slot", "track_id"]),
        tool("recording", "Aufnahme", "Aufnahme des Master-Mix starten, stoppen oder Status abfragen.",
            json!({"action": {"type": "string", "enum": ["start", "stop", "status"]}}), &["action"]),
        tool("list_network_speakers", "Netzwerk-Lautsprecher", "Listet alle Netzwerk-Lautsprecher (AirPlay, Sonos, DLNA) in einer Liste: jedes Gerät einmal mit dem Weg, der funktioniert (route), Räumen einer Sonos-Gruppe, Unterstützung (mit Grund), Auswahl, Lautstärke und Zustand.", json!({}), &[]),
        tool("set_network_speakers", "Netzwerk-Lautsprecher setzen", "Wählt die Netzwerk-Lautsprecher, auf denen der Master spielt (Liste leer = aus). IDs aus list_network_speakers (bei Sonos-Gruppen die ID der Gruppe). Lautstärke je Eintrag (0..1), Modus \"extra\" oder \"only\" (nur Netzwerk, Soundkarte nur Kopfhörer). Passwörter werden hier nie gesetzt oder ausgegeben.",
            json!({"devices": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "string"}, "volume": {"type": "number", "minimum": 0, "maximum": 1}}, "required": ["id"]}},
                   "mode": {"type": "string", "enum": ["extra", "only"]}}), &["devices"]),
        tool("list_airplay_devices", "AirPlay-Lautsprecher", "Listet die im Netzwerk gefundenen AirPlay-Lautsprecher mit ID, Modell, Unterstützung (AirPlay 1 ja, nur AirPlay 2 nein), Auswahl, Lautstärke und Zustand.", json!({}), &[]),
        tool("set_airplay_outputs", "AirPlay-Ausgänge setzen", "Wählt die AirPlay-Lautsprecher, auf denen der Master spielt (Liste leer = AirPlay aus). Lautstärke je Lautsprecher, Modus \"extra\" (zusätzlich zur Soundkarte) oder \"only\" (nur AirPlay, Soundkarte nur Kopfhörer) und Ziel-Verzögerung. Passwörter werden hier nie gesetzt oder ausgegeben.",
            json!({"devices": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "string"}, "volume": {"type": "number", "minimum": 0, "maximum": 1}}, "required": ["id"]}},
                   "mode": {"type": "string", "enum": ["extra", "only"]},
                   "latency_sec": {"type": "number", "minimum": 0.5, "maximum": 5}}), &["devices"]),
        tool("start_broadcast", "Live senden starten", "Startet die Live-Sendung (ON AIR) mit dem ausgewählten oder dem benannten Profil. Passwörter müssen schon gespeichert sein; sie werden nie ausgegeben. Profile sind nur lesbar (siehe get_status).",
            json!({"profile": {"type": "string", "description": "Name eines gespeicherten Profils"}}), &[]),
        tool("stop_broadcast", "Live senden beenden", "Beendet die Live-Sendung.", json!({}), &[]),
        tool("automix_status", "Automix-Status", "Zustand des Automix: läuft/pausiert/aus, aktueller und nächster Track, Sekunden bis zum nächsten Übergang, Fortschritt eines laufenden Übergangs, Warteschlange und Einstellungen.",
            json!({}), &[]),
        tool("automix_queue_add", "Tracks in die Automix-Liste", "Fügt Tracks aus der Bibliothek der Automix-Warteschlange hinzu: track_ids (IDs aus search_library) und/oder playlist_id (aus list_playlists). next: true = als Nächstes spielen. Beliebige Dateipfade sind nicht erlaubt.",
            json!({"track_ids": {"type": "array", "items": {"type": "integer"}},
                   "playlist_id": {"description": "ID aus list_playlists"},
                   "next": {"type": "boolean", "default": false}}), &[]),
        tool("automix_start", "Automix starten", "Startet oder setzt den Automix fort (mischt die Warteschlange im Takt auf zwei Decks).", json!({}), &[]),
        tool("automix_pause", "Automix pausieren", "Pausiert den Automix; die Decks spielen weiter, der DJ übernimmt.", json!({}), &[]),
        tool("automix_skip", "Automix: Übergang jetzt", "Mischt ab dem nächsten Takt in den nächsten Track.", json!({}), &[]),
        tool("link_mix_points", "Mix Point Link",
            "Verknüpft den Mix-Out des laufenden Decks (deck) mit dem Mix-In des Tracks auf einem anderen, gestoppten Deck (to_deck; ohne: das Partnerdeck A↔B/C↔D oder ein anderes gestopptes Deck). Das andere Deck startet am Takt des Mix-Outs taktgenau und gesynct; Fader und EQ bleiben unverändert, außer transition: true (Übergang wie Automix). cancel: true hebt den Link auf. Antwort mit Countdown in Beats.",
            json!({"deck": deck_prop(), "to_deck": deck_prop(),
                   "transition": {"type": "boolean"},
                   "cancel": {"type": "boolean"}}), &["deck"]),
        tool("suggest_next_tracks", "Passende Tracks vorschlagen",
            "Schlägt Tracks vor, die harmonisch (Camelot) und im Tempo zum laufenden (oder angegebenen) Deck passen. Bereits geladene Tracks sind ausgeschlossen.",
            json!({"deck": deck_prop(),
                   "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 10},
                   "bpm_tolerance_percent": {"type": "number", "minimum": 0, "maximum": 20, "default": 6}}), &[]),
    ]
}

fn sampler_slot(args: &Value) -> Result<usize, String> {
    let n = args
        .get("slot")
        .and_then(Value::as_u64)
        .ok_or("slot fehlt (1–16)")?;
    if (1..=16).contains(&n) {
        Ok(n as usize - 1)
    } else {
        Err("slot muss 1–16 sein".into())
    }
}

fn arg_deck(args: &Value) -> Result<usize, String> {
    args.get("deck")
        .and_then(parse_deck)
        .ok_or_else(|| "Parameter 'deck' muss \"A\"–\"D\" oder 0–3 sein".into())
}

fn num(args: &Value, k: &str) -> Option<f64> {
    args.get(k).and_then(Value::as_f64)
}

fn track_json(t: &Track) -> Value {
    json!({
        "id": t.id, "title": t.title, "artist": t.artist, "album": t.album, "genre": t.genre,
        "bpm": (t.bpm * 100.0).round() / 100.0, "key": t.key, "duration_sec": t.duration.round(),
        "play_count": t.play_count
    })
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn status(app: &CrateDeckApp) -> Value {
    let sh = &app.engine.shared;
    let decks: Vec<Value> = (0..NUM_DECKS)
        .map(|d| {
            let st = &sh.deck_status[d];
            let p = &sh.decks[d];
            let loaded = app.decks[d].loaded.as_ref().map(|l| {
                json!({"id": l.id, "title": l.title, "artist": l.artist, "key": l.key, "track_bpm": r2(l.bpm)})
            });
            let pk = app.played_key(d);
            let key = json!({
                "analysed": pk.map(|k| k.analysed.camelot_string()),
                "played": pk.map(|k| k.played.camelot_string()),
                "played_name": pk.map(|k| k.played.long_name(false)),
                "cents_off": pk.map(|k| k.cents.round()),
                "key_shift": app.ctl.key_shift(d),
            });
            let hot: Vec<Value> = (0..core_audio::HOT_CUES)
                .filter_map(|i| {
                    let h = st.hot_cues[i].get();
                    (h >= 0.0).then(|| json!({"number": i + 1, "seconds": r2(h)}))
                })
                .collect();
            let pos = st.position.get();
            let dur = st.duration.get();
            json!({
                "deck": deck_letter(d).to_string(),
                "track": loaded,
                "loading": app.decks[d].loading,
                "playing": st.playing.get(),
                "position_sec": r2(pos),
                "duration_sec": r2(dur),
                "remaining_sec": r2((dur - pos).max(0.0)),
                "bpm": r2(st.bpm.get()),
                "tempo_percent": r2((st.tempo.get() - 1.0) * 100.0),
                "pitch_range_percent": r2(p.pitch_range.get() as f64 * 100.0),
                "sync": st.sync.get(),
                "tempo_master": st.leader.get(),
                "keylock": p.keylock.get(),
                "slip": p.slip.get(),
                "slip_position_sec": Some(st.slip_position.get()).filter(|x| *x >= 0.0).map(r2),
                "reverse": st.reverse.get(),
                "key": key,
                "stems": {
                    "ready": st.stems_ready.get(),
                    "computing_percent": app.decks[d].stem_progress.map(|x| (x * 100.0).round()),
                    "vocals": r2(p.stems[0].get() as f64),
                    "drums": r2(p.stems[1].get() as f64),
                    "bass": r2(p.stems[2].get() as f64),
                    "melody": r2(p.stems[3].get() as f64),
                    "filter": {
                        "vocals": r2(p.stem_filter[0].get() as f64),
                        "drums": r2(p.stem_filter[1].get() as f64),
                        "bass": r2(p.stem_filter[2].get() as f64),
                        "melody": r2(p.stem_filter[3].get() as f64)
                    }
                },
                "beatgrid": app.decks[d].loaded.as_ref().map(|l| {
                    let t = app.library.get(l.id);
                    let pos = app.decks[d].disp_pos;
                    json!({
                        "bpm": (l.bpm * 1000.0).round() / 1000.0,
                        "local_bpm": (l.grid.bpm_at(pos) * 1000.0).round() / 1000.0,
                        "variable": l.grid.is_variable(),
                        "bpm_range": l.grid.is_variable().then(|| { let (a, b) = l.grid.bpm_range(); [r2(a), r2(b)] }),
                        "markers": grid_markers_json(&l.grid),
                        "downbeat_offset_sec": (l.grid_offset * 10000.0).round() / 10000.0,
                        "locked": t.is_some_and(|t| t.grid_locked),
                        "source": t.map(|t| match t.grid_source {
                            library::GridSource::Auto => "auto",
                            library::GridSource::Imported => "imported",
                            library::GridSource::Manual => "manual",
                        }),
                    })
                }),
                "cue_point_sec": r2(st.cue_point.get()),
                "hot_cues": hot,
                "loop": {"active": st.loop_active.get(), "in_sec": r2(st.loop_in.get()), "out_sec": r2(st.loop_out.get())},
                "channel": {
                    "volume": r2(p.fader.get() as f64),
                    "gain_db": r2(gain_to_db(p.gain.get()) as f64),
                    "eq_low_db": r2(gain_to_db(p.eq[0].get()) as f64),
                    "eq_mid_db": r2(gain_to_db(p.eq[1].get()) as f64),
                    "eq_high_db": r2(gain_to_db(p.eq[2].get()) as f64),
                    "filter": r2(p.filter.get() as f64),
                    "pfl": p.pfl.get()
                }
            })
        })
        .collect();
    let fx: Vec<Value> = (0..NUM_FX_UNITS)
        .map(|u| {
            let f = &sh.fx[u];
            let mask = f.assign.get();
            let decks: Vec<String> = (0..NUM_DECKS).filter(|d| mask & (1 << d) != 0).map(|d| deck_letter(d).to_string()).collect();
            json!({"unit": u + 1, "enabled": f.enabled.get(), "type": FxKind::from_u32(f.kind.get()).name(),
                   "wet": r2(f.wet.get() as f64), "param": r2(f.param.get() as f64), "beats": f.beats.get(), "decks": decks})
        })
        .collect();
    let m = &sh.mixer;
    let out = app.engine.output();
    json!({
        "deck_count": app.cfg.decks(),
        "automix": format!("{:?}", app.automix.state).to_lowercase(),
        "decks": decks,
        "mixer": {
            "crossfader": r2(m.crossfader.get() as f64),
            "crossfader_curve": r2(m.xfader_curve.get() as f64),
            "master_volume": r2(m.master_volume.get() as f64),
            "headphone_mix": r2(m.cue_mix.get() as f64),
            "headphone_volume": r2(m.cue_volume.get() as f64),
            "quantize": m.quantize.get(),
            "channel_fx": ChannelFx::from_u32(m.channel_fx.get()).id(),
            "eq_model": EqModel::from_u32(m.eq_model.get()).id()
        },
        "effects": fx,
        "mix_link": link_json(app),
        "recording": app.engine.recorder().is_recording(),
        "broadcast": broadcast_json(app),
        "airplay": airplay_json(app),
        "network_speakers": network_json(app),
        "midi_clock": {
            "enabled": app.cfg.sync.clock_enabled,
            "running": app.clock.is_some(),
            "ports": app.cfg.sync.clock_ports,
            "latency_ms": app.cfg.sync.clock_latency_ms,
            "bpm": app.engine.shared.clock.read().filter(|(_, s)| s.playing).map(|(_, s)| s.bpm),
        },
        "link": ableton_link_json(app),
        "audio": {
            "device": out.map(|o| o.device.clone()),
            "sample_rate": app.engine.sample_rate(),
            "dropouts": sh.master.xruns.get()
        },
        "library": {"tracks": app.library.len(), "analysis_pending": app.analyzer.pending}
    })
}

/// AirPlay output: mode, delay, speakers in use.
/// Ableton Link: enabled, peers, tempo, role (null without Link).
fn ableton_link_json(app: &CrateDeckApp) -> Value {
    #[cfg(has_link)]
    {
        let s = app.link_status();
        let role = s.as_ref().and_then(|s| s.role).map(|r| match r {
            core_audio::clock::Role::Leading => "leading",
            core_audio::clock::Role::Following => "following",
        });
        json!({
            "available": true,
            "enabled": app.cfg.sync.link_enabled,
            "peers": s.as_ref().map(|s| s.peers).unwrap_or(0),
            "tempo": s.as_ref().map(|s| s.tempo),
            "role": role,
            "quantum": app.cfg.sync.link_quantum,
            "start_stop": app.cfg.sync.link_start_stop,
            "link_as_master": app.cfg.sync.link_as_master,
        })
    }
    #[cfg(not(has_link))]
    {
        let _ = app;
        json!({ "available": false, "enabled": false, "peers": 0, "tempo": null, "role": null })
    }
}

/// All network outputs together (AirPlay and UPnP/Sonos/DLNA).
fn network_json(app: &CrateDeckApp) -> Value {
    let upnp: Vec<Value> = app
        .upnp
        .status
        .lock()
        .map(|s| {
            s.iter()
                .map(|(id, st)| {
                    let name = app
                        .cfg
                        .upnp
                        .names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.clone());
                    json!({"id": id, "name": name, "route": "upnp", "state": crate::upnp_app::status_text(st), "delay_sec": app.cfg.upnp.display_delay_secs})
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "summary": app.network_summary(),
        "airplay": airplay_json(app),
        "upnp": { "active": app.upnp.active(), "playing": app.upnp.playing(), "speakers": upnp, "error": app.upnp.error }
    })
}

fn airplay_json(app: &CrateDeckApp) -> Value {
    let o = app.airplay.output.as_ref();
    let speakers: Vec<Value> = o
        .map(|o| {
            o.status()
                .iter()
                .map(|s| json!({"id": s.id, "name": s.name, "state": crate::airplay_app::state_text(&s.state), "volume": s.volume, "delay_sec": r2(s.latency)}))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "active": o.is_some(),
        "mode": format!("{:?}", app.cfg.airplay.mode).to_lowercase(),
        "target_latency_sec": app.cfg.airplay.latency_secs,
        "delay_sec": o.map(|o| r2(o.delay_secs())),
        "speakers": speakers
    })
}

/// Broadcast state and the saved profiles (never any password).
fn broadcast_json(app: &CrateDeckApp) -> Value {
    let running = app.broadcast.running.as_ref();
    let status = running.map(|b| b.status());
    let profiles: Vec<Value> = app
        .cfg
        .broadcast
        .profiles
        .iter()
        .map(|p| {
            json!({"name": p.name, "server": format!("{:?}", p.server), "host": p.host, "port": p.port,
                   "mount": p.mount, "format": format!("{:?}", p.format), "kbps": p.kbps})
        })
        .collect();
    json!({
        "on_air": status.as_ref().is_some_and(|s| matches!(s.state, crate::broadcast::sender::State::OnAir(_))),
        "state": status.as_ref().map(|s| crate::broadcast_app::state_text(&s.state)),
        "profile": running.map(|_| app.broadcast.profile.clone()),
        "format": running.map(|b| format!("{:?}", b.format)),
        "kbps": running.map(|b| b.kbps),
        "title": running.map(|_| app.broadcast_title().to_string()),
        "dropped_frames": status.as_ref().map(|s| s.dropped_frames),
        "profiles": profiles
    })
}

fn sort_column(s: &str) -> SortColumn {
    match s {
        "title" => SortColumn::Title,
        "bpm" => SortColumn::Bpm,
        "key" => SortColumn::Key,
        "duration" => SortColumn::Duration,
        "genre" => SortColumn::Genre,
        "added" => SortColumn::Added,
        "plays" => SortColumn::Plays,
        "year" => SortColumn::Year,
        "rating" => SortColumn::Rating,
        "last_played" => SortColumn::LastPlayed,
        "album" => SortColumn::Album,
        _ => SortColumn::Artist,
    }
}

fn tracks_of(app: &CrateDeckApp, ids: &[TrackId], limit: usize) -> Value {
    let list: Vec<Value> = ids
        .iter()
        .filter_map(|id| app.library.get(*id))
        .take(limit)
        .map(track_json)
        .collect();
    json!({"total": ids.len(), "returned": list.len(), "tracks": list})
}

/// Grid markers as JSON (time, beat, BPM of the section).
fn grid_markers_json(g: &analysis::grid::BeatGrid) -> Value {
    Value::Array(
        (0..g.markers.len())
            .map(|i| {
                let m = g.markers[i];
                json!({"time_sec": (m.time * 10000.0).round() / 10000.0, "beat": m.beat,
                       "bpm": (g.bpm_at(m.time + 1e-6) * 1000.0).round() / 1000.0})
            })
            .collect(),
    )
}

/// JSON of the running Mix Point Link (null if none).
fn link_json(app: &CrateDeckApp) -> Value {
    match app.mix_link {
        Some(l) => json!({
            "from": deck_letter(l.from).to_string(),
            "to": deck_letter(l.to).to_string(),
            "start_bar": (l.out_beat / 4.0) as i64 + 1,
            "mix_in_sec": r2(l.in_time),
            "beats_left": app.link_beats_left().map(r2),
            "transition": l.plan_id.is_some(),
        }),
        None => Value::Null,
    }
}

/// JSON for `automix_status`.
fn automix_status(app: &CrateDeckApp) -> Value {
    use crate::automix::RunState;
    let a = &app.automix;
    let st = &app.engine.shared.automix;
    let track = |id: TrackId| app.library.get(id).map(track_json);
    let current = a.current.and_then(|d| {
        let id = app.decks[d].loaded.as_ref()?.id;
        Some(json!({"deck": deck_letter(d).to_string(), "track": track(id)}))
    });
    let next = a.next_track().map(|(d, id)| {
        json!({"deck": deck_letter(d).to_string(), "track": track(id), "armed": a.armed()})
    });
    let c = &app.cfg.automix;
    json!({
        "state": match a.state { RunState::Off => "off", RunState::Running => "running", RunState::Paused => "paused" },
        "pause_reason": a.pause_reason,
        "decks": crate::automix::Automix::pair(&app.cfg).map(|d| deck_letter(d).to_string()),
        "current": current,
        "next": next,
        "seconds_to_transition": app.automix_remaining().map(|s| (s * 10.0).round() / 10.0),
        "transition": app.automix_progress().map(|(o, i, p)| json!({"from": deck_letter(o).to_string(), "to": deck_letter(i).to_string(), "progress": r2(p as f64)})),
        "engine_phase": st.phase.get(),
        "queue": a.queue.iter().filter_map(|id| track(*id)).collect::<Vec<_>>(),
        "settings": {
            "transition": crate::automix::kind_label(c.transition()),
            "beats": c.beats,
            "tempo_return": c.tempo_return,
            "tempo_limit_percent": c.tempo_limit,
            "echo_out": c.echo_out,
            "end_mode": format!("{:?}", c.end_mode).to_lowercase()
        }
    })
}

/// Score how well `cand` follows `key`/`bpm` (higher is better), or `None`.
/// A suggested next track.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    /// Track.
    pub id: TrackId,
    /// Why it fits ("gleiche Tonart", …).
    pub reason: &'static str,
    /// Tempo change needed in percent.
    pub tempo_change: f64,
}

/// Tracks that mix well after deck `d` (key it plays, tempo within `tol`
/// percent), best first; loaded tracks are left out. Also returns the
/// reference key and tempo.
pub fn suggestions(
    app: &CrateDeckApp,
    d: usize,
    tol: f64,
    limit: usize,
) -> (Option<analysis::MusicalKey>, f64, Vec<Suggestion>) {
    let Some(l) = app.decks.get(d).and_then(|x| x.loaded.as_ref()) else {
        return (None, 0.0, Vec::new());
    };
    // The key the deck *plays* (key shift and tempo included).
    let key = app.played_key(d).map(|k| k.played);
    let bpm = app.engine.shared.deck_status[d].bpm.get().max(l.bpm);
    let loaded: Vec<TrackId> = (0..NUM_DECKS)
        .filter_map(|x| app.decks[x].loaded.as_ref().map(|t| t.id))
        .collect();
    let mut scored: Vec<(f64, Suggestion)> = app
        .library
        .tracks()
        .iter()
        .filter(|t| !loaded.contains(&t.id))
        .filter_map(|t| {
            match_score(key, bpm, t, tol).map(|(s, reason, diff)| {
                (
                    s,
                    Suggestion {
                        id: t.id,
                        reason,
                        tempo_change: diff,
                    },
                )
            })
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    (
        key,
        bpm,
        scored.into_iter().take(limit).map(|x| x.1).collect(),
    )
}

pub(crate) fn match_score(
    key: Option<analysis::MusicalKey>,
    bpm: f64,
    cand: &Track,
    tol: f64,
) -> Option<(f64, &'static str, f64)> {
    let mut best_diff = f64::MAX;
    if bpm > 0.0 && cand.bpm > 0.0 {
        for f in [0.5, 1.0, 2.0] {
            let d = ((cand.bpm * f) / bpm - 1.0).abs() * 100.0;
            best_diff = best_diff.min(d);
        }
        if best_diff > tol {
            return None;
        }
    } else {
        best_diff = tol;
    }
    use analysis::key::Compatibility::*;
    let (kscore, label) = match (key, analysis::MusicalKey::parse(&cand.key)) {
        (Some(a), Some(b)) => match a.compatibility(&b) {
            Perfect => (3.0, "gleiche Tonart"),
            Compatible => (2.0, "harmonisch kompatibel"),
            Energy => (1.0, "Energie-Wechsel (+2)"),
            Clash => return None,
        },
        _ => (0.5, "Tonart unbekannt"),
    };
    Some((kscore * 10.0 - best_diff, label, best_diff))
}

/// Path of a playlist folder ("Gigs / 2024"), null at the top level.
fn folder_name(app: &CrateDeckApp, mut f: Option<u64>) -> Value {
    let mut parts = Vec::new();
    while let Some(id) = f {
        let Some(x) = app.library.list_folders().iter().find(|x| x.id == id) else {
            break;
        };
        parts.push(x.name.clone());
        f = x.parent;
        if parts.len() > 32 {
            break;
        }
    }
    if parts.is_empty() {
        return Value::Null;
    }
    parts.reverse();
    Value::String(parts.join(" / "))
}

/// Execute a tool call (GUI thread).
pub fn execute(
    app: &mut CrateDeckApp,
    ctx: &egui::Context,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    let sh = app.engine.shared.clone();
    match name {
        "get_status" => Ok(status(app)),
        "search_library" => {
            let q = args.get("query").and_then(Value::as_str).unwrap_or("");
            let sort = sort_column(args.get("sort").and_then(Value::as_str).unwrap_or("artist"));
            let desc = args
                .get("descending")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limit = num(args, "limit").unwrap_or(25.0).clamp(1.0, 500.0) as usize;
            let parsed = library::search::parse(q);
            let files = app.files.now.clone();
            let mctx = library::search::MatchCtx {
                now_secs: library::now_secs(),
                missing: Some(&files.missing),
                offline: Some(&files.offline),
            };
            let ids = app
                .library
                .query_parsed(Source::Collection, &parsed, &mctx, sort, !desc);
            let mut out = tracks_of(app, &ids, limit);
            if !parsed.warnings.is_empty() {
                out["warnings"] = json!(parsed.warnings);
            }
            Ok(out)
        }
        "list_playlists" => {
            let lists: Vec<Value> = app
                .library
                .lists()
                .iter()
                .map(|l| json!({"id": l.id, "name": l.name, "kind": if l.kind == library::ListKind::Crate { "crate" } else { "playlist" }, "folder": folder_name(app, l.folder), "tracks": l.tracks.len()}))
                .collect();
            let smart: Vec<Value> = app
                .library
                .smart_lists()
                .iter()
                .map(|m| json!({"id": m.id, "name": m.name, "kind": "smart", "folder": folder_name(app, m.folder), "rules": m.rules, "match_any": m.match_any, "limit": m.limit, "tracks": app.library.source_ids(Source::Smart(m.id)).len()}))
                .collect();
            Ok(
                json!({"lists": lists, "smart_playlists": smart, "history_entries": app.library.history().len()}),
            )
        }
        "get_playlist" => {
            let pid = args.get("playlist_id").cloned().unwrap_or(Value::Null);
            let source = if pid.as_str() == Some("history") {
                Source::History
            } else {
                let id = pid
                    .as_u64()
                    .or_else(|| pid.as_str().and_then(|s| s.parse().ok()))
                    .ok_or("playlist_id fehlt")?;
                if app.library.smart(id).is_some() {
                    Source::Smart(id)
                } else if app.library.list(id).is_some() {
                    Source::List(id)
                } else {
                    return Err(format!("Playlist {id} nicht gefunden"));
                }
            };
            let ids = app.library.source_ids(source);
            Ok(tracks_of(app, &ids, 500))
        }
        "load_track" => {
            let d = arg_deck(args)?;
            let id = args
                .get("track_id")
                .and_then(Value::as_u64)
                .ok_or("track_id fehlt")?;
            let t = app
                .library
                .get(id)
                .cloned()
                .ok_or(format!("Track {id} nicht gefunden"))?;
            if sh.deck_status[d].playing.get() {
                return Err(format!(
                    "Deck {} spielt gerade – erst pausieren",
                    deck_letter(d)
                ));
            }
            if !t.path.is_file() {
                return Err(format!("Datei nicht gefunden: {}", t.path.display()));
            }
            app.load_track(d, id, ctx);
            Ok(
                json!({"ok": true, "message": format!("Lade „{}“ auf Deck {} …", t.display_name(), deck_letter(d))}),
            )
        }
        "deck_control" => {
            let d = arg_deck(args)?;
            let p = &sh.decks[d];
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            let has_track = app.decks[d].loaded.is_some();
            match action {
                "play" | "toggle_play" if !has_track => return Err("Kein Track geladen".into()),
                "play" => {
                    app.engine.send(Command::Play(d));
                }
                "pause" => {
                    app.engine.send(Command::Pause(d));
                }
                "toggle_play" => {
                    app.engine.send(Command::TogglePlay(d));
                }
                "cue" => {
                    let cue = sh.deck_status[d].cue_point.get();
                    app.engine.send(Command::Pause(d));
                    app.engine.send(Command::Seek {
                        deck: d,
                        seconds: cue,
                    });
                }
                "sync_on" => {
                    app.engine.send(Command::SetSync { deck: d, on: true });
                }
                "sync_off" => {
                    app.engine.send(Command::SetSync { deck: d, on: false });
                }
                "keylock_on" => p.keylock.set(true),
                "keylock_off" => p.keylock.set(false),
                "pfl_on" => p.pfl.set(true),
                "pfl_off" => p.pfl.set(false),
                "vinyl_on" => p.vinyl.set(true),
                "vinyl_off" => {
                    p.vinyl.set(false);
                    app.engine.send(Command::Pause(d));
                }
                "slip_on" => p.slip.set(true),
                "slip_off" => p.slip.set(false),
                "reverse_on" | "reverse_off" => {
                    app.engine.send(Command::Reverse {
                        deck: d,
                        on: action == "reverse_on",
                    });
                }
                "brake" | "spinback" => {
                    app.engine.send(Command::Brake {
                        deck: d,
                        spinback: action == "spinback",
                    });
                }
                "eject" => {
                    if sh.deck_status[d].playing.get() {
                        return Err("Deck spielt – erst pausieren".into());
                    }
                    app.engine.send(Command::Eject(d));
                    app.decks[d].loaded = None;
                }
                other => return Err(format!("Unbekannte Aktion: {other}")),
            }
            Ok(json!({"ok": true}))
        }
        "link_mix_points" => {
            let d = arg_deck(args)?;
            if args.get("cancel").and_then(Value::as_bool) == Some(true) {
                let msg = app.unlink().unwrap_or_else(|| "kein Link aktiv".into());
                return Ok(json!({"ok": true, "message": msg, "mix_link": link_json(app)}));
            }
            let to = match args.get("to_deck") {
                Some(v) => Some(parse_deck(v).ok_or("to_deck muss \"A\"–\"D\" sein")?),
                None => None,
            };
            if let Some(t) = args.get("transition").and_then(Value::as_bool) {
                app.cfg.link_transition = t;
            }
            let msg = app.link_mix_points(d, to)?;
            Ok(json!({"ok": true, "message": msg, "mix_link": link_json(app)}))
        }
        "seek" => {
            let d = arg_deck(args)?;
            let s = num(args, "seconds").ok_or("seconds fehlt")?.max(0.0);
            app.engine.send(Command::Seek {
                deck: d,
                seconds: s,
            });
            Ok(json!({"ok": true}))
        }
        "set_tempo" => {
            let d = arg_deck(args)?;
            let pct = num(args, "percent")
                .ok_or("percent fehlt")?
                .clamp(-50.0, 50.0) as f32
                / 100.0;
            let p = &sh.decks[d];
            let mut range = p.pitch_range.get();
            if pct.abs() > range {
                range = if pct.abs() <= 0.16 { 0.16 } else { 0.5 };
                p.pitch_range.set(range);
            }
            app.engine.send(Command::SetSync { deck: d, on: false });
            p.pitch.set((pct / range).clamp(-1.0, 1.0));
            Ok(json!({"ok": true, "pitch_range_percent": range * 100.0}))
        }
        "hot_cue" => {
            let d = arg_deck(args)?;
            let n = num(args, "number").ok_or("number fehlt")? as usize;
            if !(1..=8).contains(&n) {
                return Err("number muss 1–8 sein".into());
            }
            let del = args.get("action").and_then(Value::as_str) == Some("delete");
            app.engine.send(if del {
                Command::DeleteHotCue {
                    deck: d,
                    index: n - 1,
                }
            } else {
                Command::HotCue {
                    deck: d,
                    index: n - 1,
                }
            });
            Ok(json!({"ok": true}))
        }
        "loop" => {
            let d = arg_deck(args)?;
            let cmd = match args.get("action").and_then(Value::as_str).unwrap_or("") {
                "auto" => {
                    let b = num(args, "beats")
                        .unwrap_or_else(|| app.ctl.state.loop_beats[d].get())
                        .clamp(1.0 / 32.0, 32.0);
                    app.ctl.state.loop_beats[d].set(b);
                    Command::AutoLoop { deck: d, beats: b }
                }
                "exit" => {
                    if !sh.deck_status[d].loop_active.get() {
                        return Ok(json!({"ok": true, "message": "kein Loop aktiv"}));
                    }
                    Command::ReloopExit(d)
                }
                "reloop" => Command::ReloopExit(d),
                "halve" => Command::LoopHalve(d),
                "double" => Command::LoopDouble(d),
                other => return Err(format!("Unbekannte Aktion: {other}")),
            };
            app.engine.send(cmd);
            Ok(json!({"ok": true}))
        }
        "beat_jump" => {
            let d = arg_deck(args)?;
            let b = num(args, "beats").ok_or("beats fehlt")?;
            app.engine.send(Command::BeatJump { deck: d, beats: b });
            Ok(json!({"ok": true}))
        }
        "set_beatgrid" => {
            use crate::grid_edit::GridAction;
            let d = arg_deck(args)?;
            let v = num(args, "value");
            let action = match args.get("action").and_then(Value::as_str).unwrap_or("") {
                "downbeat_here" => GridAction::DownbeatHere,
                "nudge_ms" => {
                    GridAction::NudgeMs(v.ok_or("value (ms) fehlt")?.clamp(-1000.0, 1000.0))
                }
                "set_bpm" => GridAction::SetBpm(
                    v.filter(|b| (20.0..=400.0).contains(b))
                        .ok_or("value (BPM 20–400) fehlt")?,
                ),
                "double" => GridAction::Double,
                "halve" => GridAction::Halve,
                "add_marker" => GridAction::AddMarker,
                "remove_marker" => GridAction::RemoveMarker,
                "simplify" => GridAction::Simplify,
                "reset_constant" => GridAction::ResetConstant,
                "reset" => GridAction::Reset,
                "lock" => GridAction::Lock(Some(v.is_none_or(|x| x != 0.0))),
                other => return Err(format!("Unbekannte Aktion: {other}")),
            };
            let msg = app.grid_action(d, action)?;
            let l = app.decks[d].loaded.as_ref();
            let pos = app.decks[d].disp_pos;
            Ok(json!({"ok": true, "message": msg,
                "bpm": l.map(|l| (l.bpm * 1000.0).round() / 1000.0),
                "local_bpm": l.map(|l| (l.grid.bpm_at(pos) * 1000.0).round() / 1000.0),
                "variable": l.is_some_and(|l| l.grid.is_variable()),
                "markers": l.map(|l| grid_markers_json(&l.grid)),
                "downbeat_offset_sec": l.map(|l| (l.grid_offset * 10000.0).round() / 10000.0),
                "locked": app.grid_locked(d)}))
        }
        "set_channel" => {
            let d = arg_deck(args)?;
            let p = &sh.decks[d];
            if let Some(v) = num(args, "volume") {
                p.fader.set(v.clamp(0.0, 1.0) as f32);
            }
            if let Some(v) = num(args, "gain_db") {
                let knob = trim_gain_to_knob(db_to_gain(v.clamp(-12.0, 12.0) as f32));
                p.gain.set(trim_knob_to_gain(knob));
            }
            for (i, k) in [(0usize, "eq_low_db"), (1, "eq_mid_db"), (2, "eq_high_db")] {
                if let Some(v) = num(args, k) {
                    let v = v.clamp(-60.0, 6.0) as f32;
                    let g = if v <= -59.9 { 0.0 } else { db_to_gain(v) };
                    p.eq[i].set(g);
                }
            }
            if let Some(v) = num(args, "filter") {
                p.filter.set(v.clamp(-1.0, 1.0) as f32);
            }
            Ok(json!({"ok": true}))
        }
        "set_master" => {
            let m = &sh.mixer;
            if let Some(v) = num(args, "crossfader") {
                m.crossfader.set(v.clamp(-1.0, 1.0) as f32);
            }
            if let Some(v) = num(args, "master_volume") {
                m.master_volume.set(v.clamp(0.0, 1.25) as f32);
            }
            if let Some(v) = num(args, "crossfader_curve") {
                m.xfader_curve.set(v.clamp(0.0, 1.0) as f32);
                app.cfg.crossfader_curve = v.clamp(0.0, 1.0) as f32;
            }
            if let Some(v) = num(args, "headphone_mix") {
                m.cue_mix.set(v.clamp(0.0, 1.0) as f32);
            }
            if let Some(v) = num(args, "headphone_volume") {
                m.cue_volume.set(v.clamp(0.0, 1.25) as f32);
            }
            if let Some(id) = args.get("eq_model").and_then(Value::as_str) {
                let m = EqModel::from_id(id).ok_or(format!("Unbekanntes EQ-Modell: {id}"))?;
                app.set_eq_model(m);
            }
            if let Some(id) = args.get("channel_fx").and_then(Value::as_str) {
                let k = ChannelFx::from_id(id).ok_or(format!("Unbekannter Kanal-FX: {id}"))?;
                app.set_channel_fx(k);
            }
            Ok(json!({"ok": true,
                "channel_fx": ChannelFx::from_u32(sh.mixer.channel_fx.get()).id(),
                "eq_model": EqModel::from_u32(sh.mixer.eq_model.get()).id()}))
        }
        "set_effect" => {
            let u = num(args, "unit").ok_or("unit fehlt")? as usize;
            if !(1..=NUM_FX_UNITS).contains(&u) {
                return Err("unit muss 1 oder 2 sein".into());
            }
            let f = &sh.fx[u - 1];
            if let Some(t) = args.get("type").and_then(Value::as_str) {
                let k = FxKind::ALL
                    .iter()
                    .find(|k| k.name().eq_ignore_ascii_case(t))
                    .ok_or(format!("Unbekannter Effekt: {t}"))?;
                f.kind.set(*k as u32);
            }
            if let Some(v) = num(args, "wet") {
                f.wet.set(v.clamp(0.0, 1.0) as f32);
            }
            if let Some(v) = num(args, "param") {
                f.param.set(v.clamp(0.0, 1.0) as f32);
            }
            if let Some(v) = num(args, "beats") {
                f.beats.set(v.clamp(1.0 / 16.0, 8.0) as f32);
            }
            if let Some(list) = args.get("decks").and_then(Value::as_array) {
                // Keep non-deck routes (sampler bit).
                let mut mask = f.assign.get() & !((1u32 << NUM_DECKS) - 1);
                for v in list {
                    if let Some(d) = parse_deck(v) {
                        mask |= 1 << d;
                    }
                }
                f.assign.set(mask);
            }
            if let Some(b) = args.get("enabled").and_then(Value::as_bool) {
                f.enabled.set(b);
            }
            Ok(json!({"ok": true}))
        }
        "set_stems" => {
            let d = arg_deck(args)?;
            if !sh.deck_status[d].stems_ready.get() {
                return Err("Stems sind für dieses Deck noch nicht berechnet".into());
            }
            let p = &sh.decks[d];
            for (i, k) in ["vocals", "drums", "bass", "melody"].iter().enumerate() {
                if let Some(v) = num(args, k) {
                    p.stems[i].set(v.clamp(0.0, 1.0) as f32);
                }
            }
            if let Some(f) = args.get("filter") {
                for (i, k) in ["vocals", "drums", "bass", "melody"].iter().enumerate() {
                    if let Some(v) = num(f, k) {
                        let v = v.clamp(-1.0, 1.0) as f32;
                        p.stem_filter[i].set(if v.abs() < 0.02 { 0.0 } else { v });
                    }
                }
            }
            Ok(json!({"ok": true}))
        }
        "list_network_speakers" => Ok(json!({"speakers": app.network_list()})),
        "set_network_speakers" => {
            let list = args
                .get("devices")
                .and_then(Value::as_array)
                .ok_or("devices fehlt (Liste von {id, volume})")?;
            let rows = crate::netspeakers::merge(
                &app.airplay.devices,
                &app.upnp.devices,
                &app.upnp.groups,
                &app.cfg.airplay.force_airplay1,
            );
            let (mut ap, mut up) = (Vec::new(), Vec::new());
            for d in list {
                let id = d.get("id").and_then(Value::as_str).ok_or("id fehlt")?;
                let row = rows
                    .iter()
                    .find(|r| r.key == id)
                    .ok_or(format!("Lautsprecher '{id}' nicht gefunden"))?;
                if let Some(why) = &row.unsupported {
                    return Err(format!("'{}' nicht unterstützt ({why})", row.name));
                }
                let vol = d
                    .get("volume")
                    .and_then(Value::as_f64)
                    .map(|v| v.clamp(0.0, 1.0) as f32);
                if row.route == crate::netspeakers::Route::AirPlay {
                    app.cfg
                        .airplay
                        .names
                        .insert(id.to_string(), row.name.clone());
                    if let Some(v) = vol {
                        app.cfg.airplay.volumes.insert(id.to_string(), v);
                    }
                    ap.push(id.to_string());
                } else {
                    app.cfg.upnp.names.insert(id.to_string(), row.name.clone());
                    if let Some(v) = vol {
                        // A group's volume applies to every room of it.
                        let rooms: Vec<String> = row.rooms.iter().map(|r| r.udn.clone()).collect();
                        if rooms.is_empty() {
                            app.cfg.upnp.volumes.insert(id.to_string(), v);
                        }
                        for r in rooms {
                            app.cfg.upnp.volumes.insert(r, v);
                        }
                    }
                    up.push(id.to_string());
                }
            }
            app.cfg.airplay.selected = ap;
            app.cfg.upnp.selected = up;
            match args.get("mode").and_then(Value::as_str) {
                Some("only") => app.cfg.airplay.mode = crate::airplay_app::Mode::Only,
                Some("extra") => app.cfg.airplay.mode = crate::airplay_app::Mode::Extra,
                _ => {}
            }
            app.airplay_refresh();
            app.upnp_refresh();
            Ok(json!({"speakers": app.network_list()}))
        }
        "list_airplay_devices" => Ok(json!({"devices": app.airplay_list()})),
        "set_airplay_outputs" => {
            let list = args
                .get("devices")
                .and_then(Value::as_array)
                .ok_or("devices fehlt (Liste von {id, volume})")?;
            let mut ids = Vec::new();
            for d in list {
                let id = d.get("id").and_then(Value::as_str).ok_or("id fehlt")?;
                let dev = app
                    .airplay
                    .devices
                    .iter()
                    .find(|x| x.id == id)
                    .ok_or(format!("Lautsprecher '{id}' nicht gefunden"))?;
                if dev.support() != airplay::Support::Yes {
                    return Err(format!("'{}' unterstützt nur AirPlay 2", dev.name));
                }
                app.cfg
                    .airplay
                    .names
                    .insert(id.to_string(), dev.name.clone());
                if let Some(v) = d.get("volume").and_then(Value::as_f64) {
                    app.cfg
                        .airplay
                        .volumes
                        .insert(id.to_string(), v.clamp(0.0, 1.0) as f32);
                }
                ids.push(id.to_string());
            }
            app.cfg.airplay.selected = ids;
            match args.get("mode").and_then(Value::as_str) {
                Some("only") => app.cfg.airplay.mode = crate::airplay_app::Mode::Only,
                Some("extra") => app.cfg.airplay.mode = crate::airplay_app::Mode::Extra,
                _ => {}
            }
            if let Some(l) = num(args, "latency_sec") {
                app.cfg.airplay.latency_secs = l.clamp(0.5, 5.0);
            }
            app.airplay_refresh();
            Ok(json!({"devices": app.airplay_list()}))
        }
        "start_broadcast" => {
            if let Some(name) = args.get("profile").and_then(Value::as_str) {
                let i = app
                    .cfg
                    .broadcast
                    .profiles
                    .iter()
                    .position(|p| p.name == name)
                    .ok_or(format!("Profil '{name}' nicht gefunden"))?;
                app.cfg.broadcast.selected = i;
            }
            let known = app
                .cfg
                .broadcast
                .current()
                .is_some_and(|p| app.broadcast_password(&p.name).is_some());
            if !known {
                return Err(
                    "Kein Profil oder Passwort gespeichert (Einstellungen → Senden)".into(),
                );
            }
            app.start_broadcast();
            Ok(broadcast_json(app))
        }
        "stop_broadcast" => {
            app.stop_broadcast();
            Ok(broadcast_json(app))
        }
        "recording" => {
            let rec = app.engine.recorder().is_recording();
            match args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("status")
            {
                "start" if !rec => app.toggle_recording(),
                "stop" if rec => app.toggle_recording(),
                "start" | "stop" | "status" => {}
                other => return Err(format!("Unbekannte Aktion: {other}")),
            }
            let info = app.engine.recorder().info();
            Ok(json!({
                "recording": app.engine.recorder().is_recording() || args.get("action").and_then(Value::as_str) == Some("start"),
                "file": info.current.or(info.last_file).map(|p| p.display().to_string())
            }))
        }
        "set_key" => {
            let d = arg_deck(args)?;
            let flag = |k: &str| args.get(k).and_then(Value::as_bool) == Some(true);
            let message = if flag("reset") {
                app.ctl.set_key_shift(d, 0);
                None
            } else if flag("sync") {
                // Always a fresh sync (not the "press again = reset" toggle).
                app.ctl.state.key_synced[d].set(false);
                Some(app.key_sync(d)?)
            } else if let Some(s) = num(args, "shift") {
                app.ctl
                    .set_key_shift(d, s.round().clamp(-12.0, 12.0) as i32);
                None
            } else {
                return Err("Angeben: shift, sync oder reset".into());
            };
            let pk = app.played_key(d);
            Ok(json!({"ok": true, "message": message,
                "key_shift": app.ctl.key_shift(d),
                "analysed": pk.map(|k| k.analysed.camelot_string()),
                "played": pk.map(|k| k.played.camelot_string())}))
        }
        "sampler_status" => {
            let ss = &sh.sampler_status;
            let slots: Vec<Value> = app
                .sampler
                .bank
                .slots
                .iter()
                .enumerate()
                .map(|(k, s)| {
                    let st = &ss.slots[k];
                    json!({"slot": k + 1, "name": s.name, "mode": s.mode.label(), "sync": s.sync,
                        "beats": s.beats, "volume": r2(s.volume as f64),
                        "loaded": st.loaded.get(), "playing": st.playing.get(), "waiting": st.waiting.get(),
                        "problem": app.sampler.problem[k]})
                })
                .collect();
            Ok(
                json!({"bank": app.sampler.bank.name, "volume": r2(sh.sampler.volume.get() as f64), "slots": slots}),
            )
        }
        "sampler_trigger" => {
            let k = sampler_slot(args)?;
            if !sh.sampler_status.slots[k].loaded.get() {
                return Err(format!("Slot {} ist leer", k + 1));
            }
            app.engine.send(Command::SamplerTrigger(k));
            Ok(json!({"ok": true}))
        }
        "sampler_stop" => {
            match args.get("slot") {
                Some(_) => app.engine.send(Command::SamplerStop(sampler_slot(args)?)),
                None => app.engine.send(Command::SamplerStopAll),
            };
            Ok(json!({"ok": true}))
        }
        "sampler_banks" => {
            let list: Vec<Value> =
                crate::sampler_banks::list_detailed(&crate::sampler::Bank::dir())
                    .into_iter()
                    .map(|b| {
                        json!({"name": b.name, "used_slots": b.used, "readable": b.error.is_none(),
                    "active": b.name == app.sampler.bank.name})
                    })
                    .collect();
            Ok(json!({"active": app.sampler.bank.name, "banks": list}))
        }
        "sampler_bank" => {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .ok_or("name fehlt")?
                .to_string();
            let ctx = app.egui_ctx.clone();
            app.sampler_switch_bank(&name, &ctx);
            Ok(json!({"ok": true, "active": app.sampler.bank.name}))
        }
        "sampler_record" => {
            if args.get("stop").and_then(Value::as_bool) == Some(true) {
                app.sample_rec_stop();
                return Ok(json!({"ok": true, "message": "Aufnahme gestoppt"}));
            }
            app.capture.source = match args
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("master")
            {
                "master" => core_audio::capture::source::MASTER,
                "deck_a" => core_audio::capture::source::DECK0,
                "deck_b" => core_audio::capture::source::DECK0 + 1,
                "input" => core_audio::capture::source::INPUT,
                other => return Err(format!("Unbekannte Quelle: {other}")),
            };
            app.capture.beats = num(args, "beats").unwrap_or(4.0) as f32;
            app.capture.slot = match args.get("slot") {
                Some(_) => Some(sampler_slot(args)?),
                None => None,
            };
            app.sample_rec_start()?;
            Ok(json!({"ok": true, "message": "Aufnahme läuft bzw. wartet auf den nächsten Beat"}))
        }
        "sampler_load" => {
            let k = sampler_slot(args)?;
            let id = args
                .get("track_id")
                .and_then(Value::as_u64)
                .ok_or("track_id fehlt")?;
            let ctx = app.egui_ctx.clone();
            app.sampler_set_track(k, id, &ctx)?;
            Ok(json!({"ok": true, "message": "Wird im Hintergrund geladen"}))
        }
        "automix_status" => Ok(automix_status(app)),
        "automix_queue_add" => {
            let mut ids: Vec<TrackId> = Vec::new();
            if let Some(list) = args.get("track_ids").and_then(Value::as_array) {
                for v in list {
                    let id = v
                        .as_u64()
                        .ok_or("track_ids: nur Zahlen (IDs aus search_library)")?;
                    if app.library.get(id).is_none() {
                        return Err(format!("Track {id} nicht in der Bibliothek"));
                    }
                    ids.push(id);
                }
            }
            if let Some(pid) = args.get("playlist_id") {
                let id = pid
                    .as_u64()
                    .or_else(|| pid.as_str().and_then(|s| s.parse().ok()))
                    .ok_or("playlist_id ungültig")?;
                if app.library.list(id).is_none() {
                    return Err(format!("Playlist {id} nicht gefunden"));
                }
                ids.extend(app.library.source_ids(Source::List(id)));
            }
            if ids.is_empty() {
                return Err("Angeben: track_ids und/oder playlist_id".into());
            }
            let next = args.get("next").and_then(Value::as_bool) == Some(true);
            let n = app.automix_add(&ids, next);
            Ok(json!({"ok": true, "added": n, "queue_length": app.automix.queue.len()}))
        }
        "automix_start" => {
            app.automix_start();
            if app.automix.state != crate::automix::RunState::Running {
                return Err("Automix: die Liste ist leer".into());
            }
            Ok(automix_status(app))
        }
        "automix_pause" => {
            app.automix_pause(Some("MCP".into()));
            Ok(automix_status(app))
        }
        "automix_skip" => {
            app.automix_skip()?;
            Ok(json!({"ok": true, "message": "Übergang ab dem nächsten Takt"}))
        }
        "suggest_next_tracks" => {
            let reference = match args.get("deck") {
                Some(_) => Some(arg_deck(args)?),
                None => (0..NUM_DECKS)
                    .find(|&d| sh.deck_status[d].playing.get() && app.decks[d].loaded.is_some())
                    .or_else(|| (0..NUM_DECKS).find(|&d| app.decks[d].loaded.is_some())),
            };
            let d = reference.ok_or("Kein Track geladen – zuerst einen Track laden")?;
            let l = app.decks[d].loaded.as_ref().ok_or("Deck ist leer")?;
            let tol = num(args, "bpm_tolerance_percent")
                .unwrap_or(6.0)
                .clamp(0.0, 20.0);
            let limit = num(args, "limit").unwrap_or(10.0).clamp(1.0, 100.0) as usize;
            let (key, bpm, found) = suggestions(app, d, tol, limit);
            let played_key = key.map(|k| k.camelot_string()).unwrap_or_default();
            let list: Vec<Value> = found
                .iter()
                .filter_map(|s| {
                    let mut j = track_json(app.library.get(s.id)?);
                    j["reason"] = json!(s.reason);
                    j["tempo_change_percent"] = json!(r2(s.tempo_change));
                    Some(j)
                })
                .collect();
            Ok(
                json!({"reference": {"deck": deck_letter(d).to_string(), "title": l.title, "key": played_key, "analysed_key": l.key, "bpm": r2(bpm)}, "suggestions": list}),
            )
        }
        other => Err(format!("Unbekanntes Werkzeug: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(bpm: f64, key: &str) -> Track {
        Track {
            bpm,
            key: key.into(),
            ..Default::default()
        }
    }

    #[test]
    fn suggestions_respect_key_and_tempo() {
        let am = analysis::MusicalKey::parse("8A");
        assert!(match_score(am, 124.0, &t(125.0, "8A"), 6.0).is_some());
        assert!(match_score(am, 124.0, &t(125.0, "9A"), 6.0).is_some());
        assert!(
            match_score(am, 124.0, &t(125.0, "3B"), 6.0).is_none(),
            "key clash"
        );
        assert!(
            match_score(am, 124.0, &t(140.0, "8A"), 6.0).is_none(),
            "tempo too far"
        );
        assert!(
            match_score(am, 124.0, &t(62.0, "8A"), 6.0).is_some(),
            "half tempo ok"
        );
        let same = match_score(am, 124.0, &t(124.0, "8A"), 6.0).unwrap().0;
        let near = match_score(am, 124.0, &t(124.0, "9A"), 6.0).unwrap().0;
        assert!(same > near);
    }

    #[test]
    fn every_tool_has_object_schema() {
        let defs = definitions();
        assert!(defs.len() >= 15);
        for d in defs {
            assert_eq!(d["inputSchema"]["type"], "object", "{}", d["name"]);
        }
    }

    #[test]
    fn no_tool_deletes_tracks_or_writes_tags() {
        for d in definitions() {
            let name = d["name"].as_str().unwrap_or("");
            for bad in ["delete", "remove_track", "tag", "merge", "relocate"] {
                assert!(!name.contains(bad), "{name}");
            }
        }
    }
}
