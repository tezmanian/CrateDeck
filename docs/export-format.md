# CrateDeck library export format

CrateDeck writes its library as JSON (*File → Export library …*) so other
programs can read it, and as CSV for spreadsheets. This page describes
**format version 3**. Readers should check `format` and `version` and ignore
fields they do not know – later versions only add fields. Version 1 files
(CrateDeck 0.5) are the same without the fields marked *(v2)* and *(v3)*,
version 2 files without those marked *(v3)*.

## JSON

One UTF-8 JSON object:

```json
{
  "format": "cratedeck-library",
  "version": 3,
  "app_version": "0.5.0",
  "exported_at": 1764936000,
  "music_folders": ["C:\\Music", "D:\\Promos"],
  "tracks": [ … ],
  "lists": [ … ],
  "history": [ … ],
  "list_folders": [ … ],
  "smart_lists": [ … ],
  "history_breaks": [ … ],
  "volumes": [ … ],
  "folder_view": [ … ]
}
```

| Field | Type | Meaning |
|---|---|---|
| `format` | string | always `"cratedeck-library"` |
| `version` | integer | format version (this page: 3) |
| `app_version` | string | CrateDeck version that wrote the file |
| `exported_at` | integer | unix time (seconds, UTC) |
| `music_folders` | array of strings | folders imported into CrateDeck (absolute) |
| `tracks` | array | see below |
| `lists` | array | playlists and crates, see below |
| `history` | array | play history of the exported tracks, oldest first |
| `list_folders` | array | *(v2)* playlist folders, see below |
| `smart_lists` | array | *(v2)* smart playlists, see below |
| `history_breaks` | array of integers | *(v2)* unix ms where the user started a new history session by hand |
| `volumes` | array | *(v2)* the drive of each music folder, see below |
| `folder_view` | array of strings or null | *(v2)* music folders shown in the folder view; `null` = all |

An export of a selection (a playlist, a crate or a search result) contains
only those tracks, only the chosen list (or none) and only the history of
those tracks; folders, smart playlists, sessions and drives are only in a
full export.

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
| `year` | integer | release year (0 = unknown) |
| `color` | integer or null | track colour 0xRRGGBB |
| `file_format` | string | `"MP3"`, `"FLAC"`, … |
| `bitrate` | integer | kbit/s (0 = unknown) |
| `phrases` | array | *(v3)* `{"start": s, "end": s, "kind": "Intro" | "Build" | "Main" | "Break" | "Outro"}` from the phrase analysis, in order |
| `vocals` | array or null | *(v3)* regions with vocals `[start, end]` in seconds, found in the vocal stem; `null` = not known (no stems), `[]` = no vocals |
| `overview` | array of integers | *(v3)* small overview waveform, peaks 0–255 (400 values; may be empty) |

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
| `folder` | integer, optional | *(v2)* id of the playlist folder it is in (absent = top level) |
| `linked` | string, optional | *(v2)* a crate mirrored from a music folder stays connected to this directory: new files there are added (never removed) |

### Playlist folder *(v2)*

`{"id": integer, "name": string, "parent": folder id or null, "sort": integer}` –
folders nest; `sort` orders siblings. Ids share one space with lists.

### Smart playlist *(v2)*

| Field | Type | Meaning |
|---|---|---|
| `id` | integer | id (same space as lists) |
| `name` | string | name |
| `folder` | integer or null | playlist folder |
| `rules` | string | rules in the search syntax, e.g. `genre:techno bpm:124-128 rating:>=4` |
| `match_any` | bool | one rule is enough (else all must match) |
| `sort` | string or null | sort column (`"Bpm"`, `"Added"`, …) |
| `ascending` | bool | sort direction |
| `limit` | integer | at most this many tracks (0 = all) |

### Drive *(v2)*

`{"root": music folder, "volume_id": string, "label": string, "relative": path of the folder inside the drive}`.
`volume_id` is the Windows volume serial (8 hex digits), the Linux file
system UUID or the macOS volume UUID. When the drive comes back under another
letter or mount point, CrateDeck replaces `root` in every path.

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
`history`, `folders`, `settings`, `unreadable`, `list_folders`,
`smart_lists`, `history_breaks`, `volumes`, `phrases`, `vocal_regions`,
`track_extras`); the schema version (5) is in
`PRAGMA user_version`. It can be opened read-only with any SQLite tool. Do not
write to it while CrateDeck runs; for exchange use the JSON export.
