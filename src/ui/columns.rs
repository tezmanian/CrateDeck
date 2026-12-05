//! Columns of the track table: which exist, their labels and sort keys, and
//! the user's choice (visible columns in order, with widths – saved in the
//! settings for all views).

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use library::SortColumn;

/// A column of the track table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Col {
    /// Row number.
    Index,
    /// Deck the track is loaded on.
    Deck,
    /// Stems status.
    Stems,
    /// Small cover picture.
    Cover,
    /// Track colour.
    Color,
    /// Title.
    Title,
    /// Artist.
    Artist,
    /// Album.
    Album,
    /// Genre.
    Genre,
    /// BPM.
    Bpm,
    /// Key.
    Key,
    /// Duration.
    Duration,
    /// Year.
    Year,
    /// Comment.
    Comment,
    /// Rating (stars).
    Rating,
    /// Play count.
    Plays,
    /// Last played.
    LastPlayed,
    /// Date added.
    Added,
    /// File format and bitrate.
    Format,
    /// Loudness.
    Loudness,
}

impl Col {
    /// Every column, in the order of the header menu.
    pub const ALL: [Col; 20] = [
        Col::Index,
        Col::Deck,
        Col::Stems,
        Col::Cover,
        Col::Color,
        Col::Title,
        Col::Artist,
        Col::Album,
        Col::Genre,
        Col::Bpm,
        Col::Key,
        Col::Duration,
        Col::Year,
        Col::Comment,
        Col::Rating,
        Col::Plays,
        Col::LastPlayed,
        Col::Added,
        Col::Format,
        Col::Loudness,
    ];

    /// Stable id (settings).
    pub fn id(self) -> &'static str {
        match self {
            Col::Index => "index",
            Col::Deck => "deck",
            Col::Stems => "stems",
            Col::Cover => "cover",
            Col::Color => "color",
            Col::Title => "title",
            Col::Artist => "artist",
            Col::Album => "album",
            Col::Genre => "genre",
            Col::Bpm => "bpm",
            Col::Key => "key",
            Col::Duration => "duration",
            Col::Year => "year",
            Col::Comment => "comment",
            Col::Rating => "rating",
            Col::Plays => "plays",
            Col::LastPlayed => "last_played",
            Col::Added => "added",
            Col::Format => "format",
            Col::Loudness => "loudness",
        }
    }

    /// From an id.
    pub fn from_id(id: &str) -> Option<Col> {
        Col::ALL.into_iter().find(|c| c.id() == id)
    }

    /// Header label.
    pub fn label(self) -> &'static str {
        match self {
            Col::Index => "#",
            Col::Deck => tr("Deck"),
            Col::Stems => tr("Stems"),
            Col::Cover => tr("Cover"),
            Col::Color => tr("Farbe"),
            Col::Title => tr("Titel"),
            Col::Artist => "Artist",
            Col::Album => "Album",
            Col::Genre => "Genre",
            Col::Bpm => "BPM",
            Col::Key => tr("Tonart"),
            Col::Duration => tr("Länge"),
            Col::Year => tr("Jahr"),
            Col::Comment => tr("Kommentar"),
            Col::Rating => tr("Bewertung"),
            Col::Plays => tr("Gespielt"),
            Col::LastPlayed => tr("Zuletzt"),
            Col::Added => tr("Hinzugefügt"),
            Col::Format => tr("Format"),
            Col::Loudness => "LUFS",
        }
    }

    /// Sort key (None: not sortable).
    pub fn sort(self) -> Option<SortColumn> {
        Some(match self {
            Col::Index => SortColumn::Index,
            Col::Title => SortColumn::Title,
            Col::Artist => SortColumn::Artist,
            Col::Album => SortColumn::Album,
            Col::Genre => SortColumn::Genre,
            Col::Bpm => SortColumn::Bpm,
            Col::Key => SortColumn::Key,
            Col::Duration => SortColumn::Duration,
            Col::Year => SortColumn::Year,
            Col::Comment => SortColumn::Comment,
            Col::Rating => SortColumn::Rating,
            Col::Plays => SortColumn::Plays,
            Col::LastPlayed => SortColumn::LastPlayed,
            Col::Added => SortColumn::Added,
            Col::Format => SortColumn::Bitrate,
            Col::Loudness => SortColumn::Loudness,
            Col::Color => SortColumn::Color,
            Col::Deck | Col::Stems | Col::Cover => return None,
        })
    }

    /// Default width.
    pub fn width(self) -> f32 {
        match self {
            Col::Index => 40.0,
            Col::Deck => 44.0,
            Col::Stems => 56.0,
            Col::Cover => 26.0,
            Col::Color => 30.0,
            Col::Title => 300.0,
            Col::Artist => 200.0,
            Col::Album | Col::Comment => 160.0,
            Col::Genre => 120.0,
            Col::Bpm => 78.0,
            Col::Key => 56.0,
            Col::Duration => 60.0,
            Col::Year => 50.0,
            Col::Rating => 84.0,
            Col::Plays => 60.0,
            Col::LastPlayed | Col::Added => 86.0,
            Col::Format => 90.0,
            Col::Loudness => 56.0,
        }
    }
}

/// One shown column with its width.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnCfg {
    /// Column id.
    pub id: String,
    /// Width in points.
    pub width: f32,
}

/// The columns shown by default.
pub fn default_columns() -> Vec<ColumnCfg> {
    [
        Col::Index,
        Col::Deck,
        Col::Stems,
        Col::Title,
        Col::Artist,
        Col::Bpm,
        Col::Key,
        Col::Duration,
        Col::Genre,
    ]
    .into_iter()
    .map(|c| ColumnCfg {
        id: c.id().into(),
        width: c.width(),
    })
    .collect()
}

/// The shown columns (unknown ids dropped; never empty).
pub fn shown(cfg: &[ColumnCfg]) -> Vec<(Col, f32)> {
    let v: Vec<(Col, f32)> = cfg
        .iter()
        .filter_map(|c| Col::from_id(&c.id).map(|k| (k, c.width.clamp(20.0, 1200.0))))
        .collect();
    if v.is_empty() {
        shown(&default_columns())
    } else {
        v
    }
}

/// Show or hide a column (a shown one is appended at the end).
pub fn toggle(cfg: &mut Vec<ColumnCfg>, c: Col) {
    if let Some(i) = cfg.iter().position(|x| x.id == c.id()) {
        if cfg.len() > 1 {
            cfg.remove(i);
        }
    } else {
        cfg.push(ColumnCfg {
            id: c.id().into(),
            width: c.width(),
        });
    }
}

/// Move the column at `from` to position `to`.
pub fn move_col(cfg: &mut [ColumnCfg], from: usize, to: usize) {
    if from < cfg.len() && to < cfg.len() && from != to {
        let c = cfg[from].clone();
        if from < to {
            cfg[from..=to].rotate_left(1);
        } else {
            cfg[to..=from].rotate_right(1);
        }
        cfg[to] = c;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_and_move() {
        let mut c = default_columns();
        toggle(&mut c, Col::Rating);
        assert_eq!(c.last().unwrap().id, "rating");
        toggle(&mut c, Col::Index);
        assert!(!c.iter().any(|x| x.id == "index"));
        let ids = |c: &[ColumnCfg]| c.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        let before = ids(&c);
        move_col(&mut c, 0, 2);
        assert_eq!(ids(&c)[2], before[0]);
        assert_eq!(ids(&c)[0], before[1]);
        move_col(&mut c, 2, 0);
        assert_eq!(ids(&c), before);
        // Unknown ids are ignored, an empty choice falls back.
        let odd = vec![ColumnCfg {
            id: "nope".into(),
            width: 10.0,
        }];
        assert_eq!(shown(&odd).len(), default_columns().len());
        for k in Col::ALL {
            assert_eq!(Col::from_id(k.id()), Some(k));
        }
    }
}
