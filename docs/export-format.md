# CrateDeck library export format

CrateDeck writes its library as JSON (*File → Export library …*) so other
programs can read it, and as CSV for spreadsheets. This page describes
**format version 1**. Readers should check `format` and `version` and ignore
fields they do not know – later versions only add fields.

## JSON

One UTF-8 JSON object:

```json
{
  "format": "cratedeck-library",
  "version": 1,
  "app_version": "0.5.0",
  "exported_at": 1764936000,
  "music_folders": ["C:\\Music", "D:\\Promos"],
  "tracks": [ … ],
  "lists": [ … ],
  "history": [ … ]
}
```

| Field | Type | Meaning |
|---|---|---|
| `format` | string | always `"cratedeck-library"` |
| `version` | integer | format version (this page: 1) |
| `app_version` | string | CrateDeck version that wrote the file |
| `exported_at` | integer | unix time (seconds, UTC) |
| `music_folders` | array of strings | folders imported into CrateDeck (absolute) |
| `tracks` | array | see below |
| `lists` | array | playlists and crates, see below |
| `history` | array | play history of the exported tracks, oldest first |

An export of a selection (a playlist, a crate or a search result) contains
only those tracks, only the chosen list (or none) and only the history of
those tracks.

### Track

| Field | Type | Meaning |
|---|---|---|
| `id` | integer | id in the library (lists and history refer to it) |
| `path` | string | absolute path of the audio file |
| `relative` | object or null | `{"folder": "<music folder>", "path": "sub/dir/file.mp3"}` – the path inside the closest music folder, `/` as separator; `null` if the file is outside every music folder |
| `title`, `artist`, `album`, `genre`, `comment` | string | tags (may be empty) |
| `bpm` | number | main tempo (0 = unknown) |
| `key` | string | key in Camelot notation (`"8A"`), empty if unknown |
| `duration` | number | seconds |
| `grid_offset` | number | first downbeat in seconds |
| `cue_point` | number | main cue in seconds |
| `hot_cues` | array of 8 | per pad `null` or `{"position": s, "color": 0xRRGGBB as integer, "label": string}` |
| `analyzed` | bool | analysed by CrateDeck |
| `added` | integer | unix time the track was added |
| `play_count` | integer | times played |
| `last_played` | integer or null | unix time of the last play |
| `file_size` | integer | bytes (change detection) |
| `rating` | integer | 0–5 |
| `stems_cached` | bool | separated stems are stored |
| `stems_source` | string | which separator made them |
| `loudness` | number or null | integrated loudness in LUFS |
| `grid_source` | string | `"Auto"`, `"Imported"` or `"Manual"` |
| `grid_locked` | bool | grid protected against analysis and import |
| `auto_grid` | `[bpm, offset]` or null | CrateDeck's own analysis result |
| `audible` | `[start, end]` or null | first and last audible second |
| `mix_in`, `mix_out` | number or null | mix points in seconds |
| `mix_in_manual`, `mix_out_manual` | bool | the point was set by hand |
| `grid` | array | tempo markers of a variable grid (empty: constant grid from `bpm` and `grid_offset`) |
| `auto_markers` | array | variable grid of the analysis (for "reset") |

A grid marker is `{"time": seconds, "beat": integer, "bpm": number}`. Between
two markers the tempo is constant; `beat` counts beats from the first
downbeat (beat 0), so `beat % 4 == 0` is a bar start.

### List

| Field | Type | Meaning |
|---|---|---|
| `id` | integer | id |
| `name` | string | name |
| `kind` | string | `"playlist"` (order matters, a track may appear several times) or `"crate"` (a set) |
| `tracks` | array of integers | track ids in order |

### History entry

`{"played_at_ms": unix time in milliseconds, "track": track id}`.

### Moving to another computer

For each track, try `path` first. If the file is not there, take `relative`:
replace its `folder` with the new location of that music folder and append
`path` (split at `/`).

## CSV

UTF-8 with a byte order mark (so spreadsheet programs show umlauts), comma
separated, lines end with CRLF, fields with a comma, semicolon, quote or line
break are quoted (`"` doubled) – RFC 4180. One header line, then one line per
track:

`id, path, relative_path, title, artist, album, genre, comment, bpm, key,
duration_sec, rating, play_count, last_played, added, file_size,
loudness_lufs, grid_source, grid_locked, mix_in_sec, mix_out_sec,
stems_cached`

Numbers use a dot as decimal separator; empty fields mean "unknown". Cues,
grid markers, lists and history are only in the JSON export.

## Full backup (ZIP)

*File → Back up CrateDeck …* is not an exchange format but a restore point:
a ZIP with `library.sqlite` (the database, see below), `config.toml`,
`midi/*.toml` (MIDI mappings), `samplers/*.toml` (sampler banks, without the
audio files) and `manifest.json`
(`{"format": "cratedeck-backup", "version": 1, "app_version", "created_at", "files"}`).

## The database itself

`library.sqlite` in the data folder is an SQLite 3 database with plain
tables (`tracks`, `hot_cues`, `grid_markers`, `lists`, `list_items`,
`history`, `folders`, `settings`, `unreadable`); the schema version is in
`PRAGMA user_version`. It can be opened read-only with any SQLite tool. Do not
write to it while CrateDeck runs; for exchange use the JSON export.
