//! Tag editor window for one or several tracks. Fields that differ show
//! "<several>" and are only changed when the user types something. Saved
//! in the library; with "write tags into files" also into the audio files
//! (in the background, never for a track that is playing on a deck).

use std::path::PathBuf;

use eframe::egui;
use library::tags::{common, TagEdit};
use library::TrackId;

use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// One text field of the editor.
#[derive(Debug, Clone, Default)]
struct Field {
    value: String,
    original: String,
    mixed: bool,
}

impl Field {
    fn new(v: Option<String>) -> Self {
        match v {
            Some(s) => Self {
                value: s.clone(),
                original: s,
                mixed: false,
            },
            None => Self {
                mixed: true,
                ..Default::default()
            },
        }
    }

    /// The new value, if the user changed it.
    fn changed(&self) -> Option<String> {
        (self.value != self.original).then(|| self.value.clone())
    }
}

/// Open editor.
pub struct TagEditor {
    ids: Vec<TrackId>,
    title: Field,
    artist: Field,
    album: Field,
    genre: Field,
    year: Field,
    comment: Field,
    rating: Option<u8>,
    rating_changed: bool,
    cover: Option<PathBuf>,
}

impl CrateDeckApp {
    /// Open the tag editor for tracks.
    pub fn open_tag_editor(&mut self, ids: Vec<TrackId>) {
        let tracks: Vec<&library::Track> =
            ids.iter().filter_map(|i| self.library.get(*i)).collect();
        if tracks.is_empty() {
            return;
        }
        let c = common(&tracks);
        self.tag_editor = Some(TagEditor {
            ids,
            title: Field::new(c.title),
            artist: Field::new(c.artist),
            album: Field::new(c.album),
            genre: Field::new(c.genre),
            year: Field::new(
                c.year
                    .map(|y| if y > 0 { y.to_string() } else { String::new() }),
            ),
            comment: Field::new(c.comment),
            rating: c.rating,
            rating_changed: false,
            cover: None,
        });
    }

    /// Save the editor's changes.
    fn save_tags(&mut self, ed: &TagEditor) {
        let cover = match &ed.cover {
            Some(p) => match std::fs::read(p) {
                Ok(b) => Some(b),
                Err(e) => {
                    self.set_status(e.to_string(), true);
                    return;
                }
            },
            None => None,
        };
        let edit = TagEdit {
            title: ed.title.changed(),
            artist: ed.artist.changed(),
            album: ed.album.changed(),
            genre: ed.genre.changed(),
            year: ed
                .year
                .changed()
                .map(|y| y.trim().parse::<u32>().unwrap_or(0)),
            comment: ed.comment.changed(),
            rating: ed.rating.filter(|_| ed.rating_changed),
            cover,
        };
        if edit.is_empty() {
            return;
        }
        for id in &ed.ids {
            let _ = self.library.update(*id, |t| edit.apply(t));
            if edit.cover.is_some() {
                self.covers.forget(*id);
            }
        }
        self.invalidate_view();
        if !self.cfg.write_tags {
            self.set_status(
                tf!(
                    "Tags von {} Tracks gespeichert (nur in der Bibliothek)",
                    "Tags of {} tracks saved (library only)",
                    ed.ids.len()
                ),
                false,
            );
            return;
        }
        // Files on a deck are left alone (they may be read right now).
        let playing: Vec<TrackId> = (0..core_audio::NUM_DECKS)
            .filter_map(|d| self.decks[d].loaded.as_ref().map(|l| l.id))
            .collect();
        let files: Vec<(TrackId, PathBuf)> = ed
            .ids
            .iter()
            .filter(|i| !playing.contains(i))
            .filter_map(|i| self.library.get(*i).map(|t| (*i, t.path.clone())))
            .collect();
        let skipped = ed.ids.len() - files.len();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut errors = Vec::new();
            for (_, p) in &files {
                if let Err(e) = library::tags::write_to_file(p, &edit) {
                    errors.push(format!("{}: {e}", p.display()));
                }
            }
            let ok = files.len() - errors.len();
            let r = if errors.is_empty() {
                Ok(tf!(
                    "Tags in {ok} Dateien geschrieben{}",
                    "Tags written into {ok} files{}",
                    if skipped > 0 {
                        tf!(
                            " – {skipped} geladene Tracks übersprungen",
                            " – {skipped} loaded tracks skipped"
                        )
                    } else {
                        String::new()
                    }
                ))
            } else {
                tracing::warn!("Tags schreiben: {}", errors.join("; "));
                Err(tf!(
                    "Tags in {ok} Dateien geschrieben, {} fehlgeschlagen (siehe Log)",
                    "Tags written into {ok} files, {} failed (see the log)",
                    errors.len()
                ))
            };
            let _ = tx.send(r);
        });
        self.lib_io.job = Some(rx);
    }
}

fn row(ui: &mut egui::Ui, label: &str, f: &mut Field) {
    ui.label(label);
    let hint = if f.mixed { tr("<mehrere>") } else { "" };
    ui.add(
        egui::TextEdit::singleline(&mut f.value)
            .hint_text(hint)
            .desired_width(320.0),
    );
    ui.end_row();
}

/// The editor window.
pub fn window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(mut ed) = app.tag_editor.take() else {
        return;
    };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    egui::Window::new(tf!(
        "Tags bearbeiten ({} Tracks)",
        "Edit tags ({} tracks)",
        ed.ids.len()
    ))
    .open(&mut open)
    .collapsible(false)
    .resizable(false)
    .show(ctx, |ui| {
        egui::Grid::new("tag_grid")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                row(ui, tr("Titel"), &mut ed.title);
                row(ui, "Artist", &mut ed.artist);
                row(ui, "Album", &mut ed.album);
                row(ui, "Genre", &mut ed.genre);
                row(ui, tr("Jahr"), &mut ed.year);
                row(ui, tr("Kommentar"), &mut ed.comment);
                ui.label(tr("Bewertung"));
                ui.horizontal(|ui| {
                    for k in 0..=5u8 {
                        let label = if k == 0 {
                            "–".to_string()
                        } else {
                            "★".repeat(k as usize)
                        };
                        if ui.selectable_label(ed.rating == Some(k), label).clicked() {
                            ed.rating = Some(k);
                            ed.rating_changed = true;
                        }
                    }
                    if ed.rating.is_none() {
                        ui.label(tr("<mehrere>"));
                    }
                });
                ui.end_row();
                ui.label(tr("Cover"));
                ui.horizontal(|ui| {
                    if ui.button(tr("Bild wählen …")).clicked() {
                        ed.cover = rfd::FileDialog::new()
                            .add_filter(tr("Bild"), &["jpg", "jpeg", "png"])
                            .pick_file();
                    }
                    if let Some(p) = &ed.cover {
                        ui.label(p.file_name().unwrap_or_default().to_string_lossy());
                    }
                });
                ui.end_row();
            });
        ui.separator();
        ui.checkbox(
            &mut app.cfg.write_tags,
            tr("Tags auch in die Dateien schreiben (sonst nur in der Bibliothek)"),
        );
        ui.horizontal(|ui| {
            if ui.button(tr("Speichern")).clicked() {
                save = true;
            }
            if ui.button(tr("Abbrechen")).clicked() {
                cancel = true;
            }
        });
    });
    if save {
        app.save_tags(&ed);
    } else if open && !cancel {
        app.tag_editor = Some(ed);
    }
}
