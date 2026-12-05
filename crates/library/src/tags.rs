//! Editing tags of one or many tracks: the common values of a selection
//! ("<several>" where they differ), applying only the fields the user
//! changed, and writing them back into the audio file (lofty).

use std::path::Path;

use crate::Track;

/// Values shared by all tracks of a selection (`None` = they differ).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Common {
    /// Title.
    pub title: Option<String>,
    /// Artist.
    pub artist: Option<String>,
    /// Album.
    pub album: Option<String>,
    /// Genre.
    pub genre: Option<String>,
    /// Year (0 = none).
    pub year: Option<u32>,
    /// Comment.
    pub comment: Option<String>,
    /// Rating.
    pub rating: Option<u8>,
}

fn same<T: PartialEq + Clone>(tracks: &[&Track], f: impl Fn(&Track) -> T) -> Option<T> {
    let first = f(tracks.first()?);
    tracks.iter().all(|t| f(t) == first).then_some(first)
}

/// Common values of some tracks.
pub fn common(tracks: &[&Track]) -> Common {
    Common {
        title: same(tracks, |t| t.title.clone()),
        artist: same(tracks, |t| t.artist.clone()),
        album: same(tracks, |t| t.album.clone()),
        genre: same(tracks, |t| t.genre.clone()),
        year: same(tracks, |t| t.year),
        comment: same(tracks, |t| t.comment.clone()),
        rating: same(tracks, |t| t.rating),
    }
}

/// Changes to apply (`None` = leave as it is).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TagEdit {
    /// Title.
    pub title: Option<String>,
    /// Artist.
    pub artist: Option<String>,
    /// Album.
    pub album: Option<String>,
    /// Genre.
    pub genre: Option<String>,
    /// Year (0 = none).
    pub year: Option<u32>,
    /// Comment.
    pub comment: Option<String>,
    /// Rating 0..5.
    pub rating: Option<u8>,
    /// New cover picture (image bytes).
    pub cover: Option<Vec<u8>>,
}

impl TagEdit {
    /// Nothing changes.
    pub fn is_empty(&self) -> bool {
        *self == TagEdit::default()
    }

    /// Apply to a track (only the changed fields).
    pub fn apply(&self, t: &mut Track) {
        let set = |dst: &mut String, v: &Option<String>| {
            if let Some(v) = v {
                *dst = v.trim().to_string();
            }
        };
        set(&mut t.title, &self.title);
        set(&mut t.artist, &self.artist);
        set(&mut t.album, &self.album);
        set(&mut t.genre, &self.genre);
        set(&mut t.comment, &self.comment);
        if let Some(y) = self.year {
            t.year = y;
        }
        if let Some(r) = self.rating {
            t.rating = r.min(5);
        }
        t.update_search_text();
    }
}

/// Write the changed fields into the audio file's tag (the main tag type of
/// the format; created if there is none). Ratings are only kept in the
/// library (no common tag field across formats).
///
/// The file is never damaged: the tags are written into a copy, the copy
/// is read back and checked, and only then replaces the original.
pub fn write_to_file(path: &Path, e: &TagEdit) -> Result<(), String> {
    let ext = path
        .extension()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_default();
    let tmp = path.with_extension(format!("cratedeck-tmp.{ext}"));
    std::fs::copy(path, &tmp).map_err(|e| e.to_string())?;
    let r = write_into(&tmp, e).and_then(|()| verify(&tmp, e));
    match r {
        Ok(()) => std::fs::rename(&tmp, path).map_err(|e| e.to_string()),
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            Err(err)
        }
    }
}

/// Do the written tags read back as intended?
fn verify(path: &Path, e: &TagEdit) -> Result<(), String> {
    let t = crate::scan::read_track(path);
    let ok = |want: &Option<String>, got: &str| want.as_ref().is_none_or(|w| w.trim() == got);
    if ok(&e.title, &t.title)
        && ok(&e.artist, &t.artist)
        && ok(&e.album, &t.album)
        && ok(&e.genre, &t.genre)
        && ok(&e.comment, &t.comment)
        && e.year.is_none_or(|y| y == t.year)
    {
        Ok(())
    } else {
        Err("Tags liessen sich nach dem Schreiben nicht wieder lesen – Datei unverändert".into())
    }
}

fn write_into(path: &Path, e: &TagEdit) -> Result<(), String> {
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::Tag;
    let mut file = std::panic::catch_unwind(|| lofty::read_from_path(path))
        .map_err(|_| "Datei nicht lesbar".to_string())?
        .map_err(|e| e.to_string())?;
    let tag_type = file.primary_tag_type();
    if file.tag(tag_type).is_none() {
        file.insert_tag(Tag::new(tag_type));
    }
    let tag = file
        .tag_mut(tag_type)
        .ok_or_else(|| "Kein Tag möglich".to_string())?;
    if let Some(v) = &e.title {
        tag.set_title(v.trim().to_string());
    }
    if let Some(v) = &e.artist {
        tag.set_artist(v.trim().to_string());
    }
    if let Some(v) = &e.album {
        tag.set_album(v.trim().to_string());
    }
    if let Some(v) = &e.genre {
        tag.set_genre(v.trim().to_string());
    }
    if let Some(v) = &e.comment {
        tag.set_comment(v.trim().to_string());
    }
    if let Some(y) = e.year {
        if y > 0 {
            tag.set_year(y);
        } else {
            tag.remove_year();
        }
    }
    if let Some(bytes) = &e.cover {
        let mut reader = std::io::Cursor::new(bytes.clone());
        let mut pic =
            lofty::picture::Picture::from_reader(&mut reader).map_err(|e| e.to_string())?;
        pic.set_pic_type(lofty::picture::PictureType::CoverFront);
        // Replace an existing front cover.
        while let Some(i) = tag
            .pictures()
            .iter()
            .position(|p| p.pic_type() == lofty::picture::PictureType::CoverFront)
        {
            tag.remove_picture(i);
        }
        tag.push_picture(pic);
    }
    file.save_to_path(path, WriteOptions::default())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(title: &str, artist: &str, year: u32) -> Track {
        Track {
            title: title.into(),
            artist: artist.into(),
            album: "Same".into(),
            year,
            ..Default::default()
        }
    }

    #[test]
    fn several_tracks_change_only_the_changed_fields() {
        let a = t("One", "X", 2020);
        let b = t("Two", "Y", 2020);
        let c = common(&[&a, &b]);
        assert_eq!(c.title, None, "different → <several>");
        assert_eq!(c.album.as_deref(), Some("Same"));
        assert_eq!(c.year, Some(2020));
        // Only the genre is changed for both.
        let e = TagEdit {
            genre: Some(" Techno ".into()),
            ..Default::default()
        };
        let (mut a2, mut b2) = (a.clone(), b.clone());
        e.apply(&mut a2);
        e.apply(&mut b2);
        assert_eq!((a2.title.as_str(), a2.genre.as_str()), ("One", "Techno"));
        assert_eq!((b2.title.as_str(), b2.artist.as_str()), ("Two", "Y"));
        assert!(a2.search_text.contains("techno"));
        assert!(TagEdit::default().is_empty());
    }
}

#[cfg(test)]
mod files {
    //! Writing into real (tiny, generated) MP3, FLAC and M4A files.
    use super::*;

    fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    /// One second of silence as MPEG-1 Layer III frames (128 kbit/s).
    fn mp3() -> Vec<u8> {
        let mut v = Vec::new();
        for _ in 0..39 {
            let mut f = vec![0u8; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            v.extend(f);
        }
        v
    }

    fn flac() -> Vec<u8> {
        use flacenc::component::BitRepr;
        use flacenc::error::Verify;
        let samples = vec![0i32; 44_100 * 2];
        let src = flacenc::source::MemSource::from_samples(&samples, 2, 16, 44_100);
        let cfg = flacenc::config::Encoder::default().into_verified().unwrap();
        let stream = flacenc::encode_with_fixed_block_size(&cfg, src, 4096).unwrap();
        let mut sink = flacenc::bitsink::ByteSink::new();
        stream.write(&mut sink).unwrap();
        // Real FLAC files carry more metadata after STREAMINFO; add a
        // padding block (STREAMINFO is then no longer the last block).
        let mut v = sink.as_slice().to_vec();
        v[4] &= 0x7F;
        let mut pad = vec![0x81u8, 0, 0, 64];
        pad.extend([0u8; 64]);
        v.splice(42..42, pad);
        v
    }

    /// A minimal AAC-in-MP4 file without samples (enough for tags).
    fn m4a() -> Vec<u8> {
        let mut ftyp = b"M4A ".to_vec();
        ftyp.extend_from_slice(&0u32.to_be_bytes());
        ftyp.extend_from_slice(b"M4A mp42isom");
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[20..24].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        mvhd[24..26].copy_from_slice(&0x0100u16.to_be_bytes());
        for (i, v) in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000]
            .iter()
            .enumerate()
        {
            mvhd[36 + i * 4..40 + i * 4].copy_from_slice(&v.to_be_bytes());
        }
        mvhd[96..100].copy_from_slice(&2u32.to_be_bytes());
        let mut tkhd = vec![0u8; 84];
        tkhd[3] = 7;
        tkhd[12..16].copy_from_slice(&1u32.to_be_bytes());
        tkhd[20..24].copy_from_slice(&1000u32.to_be_bytes());
        tkhd[36..38].copy_from_slice(&0x0100u16.to_be_bytes());
        for (i, v) in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000]
            .iter()
            .enumerate()
        {
            tkhd[40 + i * 4..44 + i * 4].copy_from_slice(&v.to_be_bytes());
        }
        let mut mdhd = vec![0u8; 24];
        mdhd[12..16].copy_from_slice(&44_100u32.to_be_bytes());
        mdhd[16..20].copy_from_slice(&44_100u32.to_be_bytes());
        mdhd[20..22].copy_from_slice(&0x55C4u16.to_be_bytes());
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0u8; 13]);
        let smhd = vec![0u8; 8];
        let mut dref = vec![0, 0, 0, 0, 0, 0, 0, 1];
        dref.extend(atom(b"url ", &[0, 0, 0, 1]));
        let dinf = atom(b"dinf", &atom(b"dref", &dref));
        // esds: ES descriptor with an AAC-LC 44.1 kHz stereo config.
        let esds = [
            0u8, 0, 0, 0, 0x03, 25, 0, 1, 0, 0x04, 17, 0x40, 0x15, 0, 0, 0, 0, 0x01, 0xF4, 0, 0,
            0x01, 0xF4, 0, 0x05, 2, 0x12, 0x10, 0x06, 1, 2,
        ];
        let mut mp4a = vec![0u8; 6];
        mp4a.extend_from_slice(&1u16.to_be_bytes());
        mp4a.extend_from_slice(&[0u8; 8]);
        mp4a.extend_from_slice(&2u16.to_be_bytes());
        mp4a.extend_from_slice(&16u16.to_be_bytes());
        mp4a.extend_from_slice(&[0u8; 4]);
        mp4a.extend_from_slice(&(44_100u32 << 16).to_be_bytes());
        mp4a.extend(atom(b"esds", &esds));
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(atom(b"mp4a", &mp4a));
        let empty = vec![0u8; 8];
        let stsz = vec![0u8; 12];
        let mut stbl = atom(b"stsd", &stsd);
        stbl.extend(atom(b"stts", &empty));
        stbl.extend(atom(b"stsc", &empty));
        stbl.extend(atom(b"stsz", &stsz));
        stbl.extend(atom(b"stco", &empty));
        let mut minf = atom(b"smhd", &smhd);
        minf.extend(dinf);
        minf.extend(atom(b"stbl", &stbl));
        let mut mdia = atom(b"mdhd", &mdhd);
        mdia.extend(atom(b"hdlr", &hdlr));
        mdia.extend(atom(b"minf", &minf));
        let mut trak = atom(b"tkhd", &tkhd);
        trak.extend(atom(b"mdia", &mdia));
        let mut moov = atom(b"mvhd", &mvhd);
        moov.extend(atom(b"trak", &trak));
        let mut file = atom(b"ftyp", &ftyp);
        file.extend(atom(b"moov", &moov));
        file.extend(atom(b"mdat", &[]));
        file
    }

    fn png() -> Vec<u8> {
        // 1×1 red PNG.
        vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52,
            0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90, 0x77, 0x53, 0xDE, 0, 0, 0, 0x0C, 0x49,
            0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0, 0, 0x03, 0x01, 0x01, 0, 0x18,
            0xDD, 0x8D, 0xB0, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ]
    }

    #[test]
    fn tags_are_written_into_mp3_flac_and_m4a_and_read_back() {
        let dir = std::env::temp_dir().join(format!("cratedeck_tags_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let edit = TagEdit {
            title: Some("Nüe Title".into()),
            artist: Some("Ärtist".into()),
            album: Some("Album".into()),
            genre: Some("Deep House".into()),
            year: Some(2024),
            comment: Some("a comment".into()),
            rating: Some(4),
            cover: Some(png()),
        };
        for (name, bytes) in [("t.mp3", mp3()), ("t.flac", flac()), ("t.m4a", m4a())] {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            write_to_file(&p, &edit).unwrap_or_else(|e| panic!("{name}: {e}"));
            let t = crate::scan::read_track(&p);
            assert_eq!(t.title, "Nüe Title", "{name}");
            assert_eq!(t.artist, "Ärtist", "{name}");
            assert_eq!(
                (t.album.as_str(), t.genre.as_str()),
                ("Album", "Deep House"),
                "{name}"
            );
            assert_eq!(t.year, 2024, "{name}");
            assert_eq!(t.comment, "a comment", "{name}");
            assert!(crate::scan::read_cover(&p).is_some(), "{name}: cover");
            // Only the changed field changes on a second edit.
            write_to_file(
                &p,
                &TagEdit {
                    genre: Some("Techno".into()),
                    ..Default::default()
                },
            )
            .unwrap();
            let t = crate::scan::read_track(&p);
            assert_eq!(
                (t.title.as_str(), t.genre.as_str()),
                ("Nüe Title", "Techno"),
                "{name}"
            );
        }
        // A file whose tags cannot be read back is left exactly as it was.
        let p = dir.join("odd.flac");
        let mut odd = flac();
        odd[4] |= 0x80;
        odd.drain(42..42 + 68);
        std::fs::write(&p, &odd).unwrap();
        assert!(write_to_file(&p, &edit).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), odd, "unchanged");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            4,
            "no temporary file left"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
