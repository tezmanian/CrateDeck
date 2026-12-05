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
pub fn write_to_file(path: &Path, e: &TagEdit) -> Result<(), String> {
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
    tag.save_to_path(path, WriteOptions::default())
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
