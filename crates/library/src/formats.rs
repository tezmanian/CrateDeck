//! Playlist files for other programs: M3U8 and the rekordbox XML format
//! (tracks with cues, beatgrid incl. tempo markers, playlists in folders),
//! which rekordbox imports – e.g. to export to USB from there.

use std::fmt::Write as _;
use std::path::Path;

use crate::{Library, Track, TrackId};

/// A playlist as M3U8 (UTF-8, `#EXTINF` with duration and "Artist - Title").
pub fn m3u8(lib: &Library, ids: &[TrackId]) -> String {
    let mut out = String::from("#EXTM3U\n");
    for id in ids {
        if let Some(t) = lib.get(*id) {
            let name = if t.artist.is_empty() {
                t.title.clone()
            } else {
                format!("{} - {}", t.artist, t.title)
            };
            let _ = writeln!(out, "#EXTINF:{},{}", t.duration.round() as i64, name);
            let _ = writeln!(out, "{}", t.path.display());
        }
    }
    out
}

fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => o.push(c),
        }
    }
    o
}

/// `file://localhost/...` URL of a path (as rekordbox writes it).
pub fn rekordbox_location(p: &Path) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
    const SET: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'%')
        .add(b'<')
        .add(b'>')
        .add(b'?')
        .add(b'`')
        .add(b'{')
        .add(b'}');
    let s = p.to_string_lossy().replace('\\', "/");
    let s = if s.starts_with('/') {
        s
    } else {
        format!("/{s}")
    };
    format!("file://localhost{}", utf8_percent_encode(&s, SET))
}

fn rating_255(r: u8) -> u32 {
    [0, 51, 102, 153, 204, 255][r.min(5) as usize]
}

fn track_xml(out: &mut String, xml_id: usize, t: &Track) {
    let key = analysis::MusicalKey::parse(&t.key)
        .map(|k| k.name())
        .unwrap_or_default();
    let _ = write!(
        out,
        "    <TRACK TrackID=\"{xml_id}\" Name=\"{}\" Artist=\"{}\" Album=\"{}\" Genre=\"{}\" Kind=\"{} File\" Size=\"{}\" TotalTime=\"{}\" Year=\"{}\" AverageBpm=\"{:.2}\" BitRate=\"{}\" Comments=\"{}\" PlayCount=\"{}\" Rating=\"{}\" Location=\"{}\" Tonality=\"{}\">\n",
        xml_escape(&t.title),
        xml_escape(&t.artist),
        xml_escape(&t.album),
        xml_escape(&t.genre),
        xml_escape(&t.file_format),
        t.file_size,
        t.duration.round() as i64,
        t.year,
        t.bpm,
        t.bitrate,
        xml_escape(&t.comment),
        t.play_count,
        rating_255(t.rating),
        xml_escape(&rekordbox_location(&t.path)),
        xml_escape(&key),
    );
    // Beatgrid: one TEMPO per marker (Battito = position in the bar).
    let g = t.beat_grid();
    if !g.is_empty() {
        for m in &g.markers {
            let _ = writeln!(
                out,
                "      <TEMPO Inizio=\"{:.3}\" Bpm=\"{:.2}\" Metro=\"4/4\" Battito=\"{}\"/>",
                m.time,
                g.bpm_at(m.time + 1e-6),
                m.beat.rem_euclid(4) + 1
            );
        }
    }
    // Memory cue (Num -1) and hot cues with their colours.
    if t.cue_point > 0.0 {
        let _ = writeln!(
            out,
            "      <POSITION_MARK Name=\"\" Type=\"0\" Start=\"{:.3}\" Num=\"-1\"/>",
            t.cue_point
        );
    }
    for (slot, h) in t.hot_cues.iter().enumerate() {
        if let Some(h) = h {
            let _ = writeln!(
                out,
                "      <POSITION_MARK Name=\"{}\" Type=\"0\" Start=\"{:.3}\" Num=\"{slot}\" Red=\"{}\" Green=\"{}\" Blue=\"{}\"/>",
                xml_escape(&h.label),
                h.position,
                (h.color >> 16) & 0xFF,
                (h.color >> 8) & 0xFF,
                h.color & 0xFF
            );
        }
    }
    out.push_str("    </TRACK>\n");
}

/// The library (or some lists) as rekordbox XML. `lists`: the playlists
/// and crates to include (None = all); their playlist folders come along.
pub fn rekordbox_xml(lib: &Library, lists: Option<&[u64]>) -> String {
    let chosen: Vec<&crate::TrackList> = lib
        .lists()
        .iter()
        .filter(|l| lists.is_none_or(|w| w.contains(&l.id)))
        .collect();
    let tracks: Vec<&Track> = match lists {
        None => lib.tracks().iter().collect(),
        Some(_) => {
            let mut seen = std::collections::HashSet::new();
            chosen
                .iter()
                .flat_map(|l| &l.tracks)
                .filter(|id| seen.insert(**id))
                .filter_map(|id| lib.get(*id))
                .collect()
        }
    };
    let xml_id: std::collections::HashMap<TrackId, usize> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id, i + 1))
        .collect();
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<DJ_PLAYLISTS Version=\"1.0.0\">\n",
    );
    let _ = writeln!(
        out,
        "  <PRODUCT Name=\"CrateDeck\" Version=\"{}\" Company=\"\"/>",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, "  <COLLECTION Entries=\"{}\">", tracks.len());
    for t in &tracks {
        track_xml(&mut out, xml_id[&t.id], t);
    }
    out.push_str("  </COLLECTION>\n  <PLAYLISTS>\n");
    // Folders as Type="0" nodes, lists as Type="1".
    fn node(
        out: &mut String,
        lib: &Library,
        folder: Option<u64>,
        chosen: &[&crate::TrackList],
        ids: &std::collections::HashMap<TrackId, usize>,
        depth: usize,
    ) {
        let pad = "  ".repeat(depth + 2);
        let mut sub: Vec<&crate::ListFolder> = lib
            .list_folders()
            .iter()
            .filter(|f| f.parent == folder)
            .collect();
        sub.sort_by_key(|f| f.sort);
        for f in sub {
            // Only folders that contain a chosen list somewhere.
            let mut inner = String::new();
            node(&mut inner, lib, Some(f.id), chosen, ids, depth + 1);
            if inner.is_empty() {
                continue;
            }
            let count = inner.matches("\n").count();
            let _ = writeln!(
                out,
                "{pad}<NODE Type=\"0\" Name=\"{}\" Count=\"{count}\">",
                xml_escape(&f.name)
            );
            out.push_str(&inner);
            let _ = writeln!(out, "{pad}</NODE>");
        }
        for l in chosen.iter().filter(|l| l.folder == folder) {
            let entries: Vec<usize> = l
                .tracks
                .iter()
                .filter_map(|t| ids.get(t).copied())
                .collect();
            let _ = writeln!(
                out,
                "{pad}<NODE Name=\"{}\" Type=\"1\" KeyType=\"0\" Entries=\"{}\">",
                xml_escape(&l.name),
                entries.len()
            );
            for e in entries {
                let _ = writeln!(out, "{pad}  <TRACK Key=\"{e}\"/>");
            }
            let _ = writeln!(out, "{pad}</NODE>");
        }
    }
    let mut inner = String::new();
    node(&mut inner, lib, None, &chosen, &xml_id, 1);
    let _ = writeln!(
        out,
        "    <NODE Type=\"0\" Name=\"ROOT\" Count=\"{}\">",
        chosen.len()
    );
    out.push_str(&inner);
    out.push_str("    </NODE>\n  </PLAYLISTS>\n</DJ_PLAYLISTS>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GridSource, HotCue, Library, ListKind};

    fn sample() -> Library {
        let mut lib = Library::in_memory();
        let mut a = Track {
            path: "C:/Music/Deep & Dark/A \"one\".mp3".into(),
            title: "A <one>".into(),
            artist: "Ärtist".into(),
            album: "Al".into(),
            genre: "House".into(),
            bpm: 124.0,
            grid_offset: 0.25,
            key: "8A".into(),
            duration: 300.0,
            cue_point: 0.25,
            ..Default::default()
        };
        a.hot_cues[0] = Some(HotCue {
            position: 32.5,
            color: 0x28E214,
            label: "Drop".into(),
        });
        a.hot_cues[3] = Some(HotCue {
            position: 64.0,
            color: 0xE53935,
            label: String::new(),
        });
        let mut b = Track {
            path: "C:/Music/b.flac".into(),
            title: "B".into(),
            duration: 240.0,
            ..Default::default()
        };
        let g = analysis::grid::BeatGrid::constant(120.0, 0.5)
            .with_marker_at(64.5)
            .with_bpm_at(126.0, 70.0);
        b.set_beat_grid(&g);
        b.grid_source = GridSource::Manual;
        let ids = lib.add_scanned(vec![a, b]).unwrap();
        let f = lib.create_list_folder("Gigs", None).unwrap();
        let p = lib.create_list("Club", ListKind::Playlist).unwrap();
        lib.add_to_list(p, &[ids[1], ids[0], ids[1]]).unwrap();
        lib.move_to_folder(p, Some(f)).unwrap();
        let q = lib.create_list("Top", ListKind::Playlist).unwrap();
        lib.add_to_list(q, &[ids[0]]).unwrap();
        lib
    }

    #[test]
    fn m3u8_lists_paths_with_info() {
        let lib = sample();
        let ids: Vec<u64> = lib.tracks().iter().map(|t| t.id).collect();
        let m = m3u8(&lib, &ids);
        assert!(m.starts_with("#EXTM3U\n#EXTINF:300,Ärtist - A <one>\n"));
        assert!(m.contains("C:/Music/b.flac"));
    }

    #[test]
    fn rekordbox_xml_round_trip() {
        let lib = sample();
        let xml = rekordbox_xml(&lib, None);
        let ext = crate::external::parse_rekordbox_xml(&xml).unwrap();
        let mut back = Library::in_memory();
        back.merge_external(ext).unwrap();
        assert_eq!(back.len(), 2);
        for t in lib.tracks() {
            let r = back.find_by_path(&t.path).expect("same path");
            assert_eq!(
                (r.title.as_str(), r.artist.as_str()),
                (t.title.as_str(), t.artist.as_str())
            );
            assert_eq!(
                (r.album.as_str(), r.genre.as_str(), r.key.as_str()),
                (t.album.as_str(), t.genre.as_str(), t.key.as_str())
            );
            assert!((r.duration - t.duration).abs() < 0.6);
            for s in 0..crate::HOT_CUES {
                let (x, y) = (&r.hot_cues[s], &t.hot_cues[s]);
                assert_eq!(x.is_some(), y.is_some(), "slot {s}");
                if let (Some(x), Some(y)) = (x, y) {
                    assert!((x.position - y.position).abs() < 1e-3);
                    assert_eq!(x.color, y.color);
                }
            }
            if t.cue_point > 0.0 {
                assert!((r.cue_point - t.cue_point).abs() < 1e-3);
            }
            // The grid: same beats everywhere (also across tempo markers).
            let (gr, gt) = (r.beat_grid(), t.beat_grid());
            assert_eq!(gr.is_variable(), gt.is_variable());
            for k in 0..200 {
                let at = k as f64 * 1.3;
                assert!(
                    (gr.beat_at(at) - gt.beat_at(at)).abs() < 1e-3,
                    "beat at {at}"
                );
            }
        }
        // Playlists with order, repeats and their folder.
        let club = back.lists().iter().find(|l| l.name == "Club").unwrap();
        let ids: Vec<String> = club
            .tracks
            .iter()
            .map(|i| back.get(*i).unwrap().title.clone())
            .collect();
        assert_eq!(ids, vec!["B", "A <one>", "B"]);
        let folder = back
            .list_folders()
            .iter()
            .find(|f| Some(f.id) == club.folder)
            .expect("in a folder");
        assert_eq!(folder.name, "Gigs");
        let top = back.lists().iter().find(|l| l.name == "Top").unwrap();
        assert_eq!(top.folder, None);
    }
}
