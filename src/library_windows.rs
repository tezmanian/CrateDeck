//! Library windows: smart playlist editor, import mode, duplicates, and the
//! M3U8 / rekordbox XML export.

use std::path::PathBuf;

use crossbeam_channel::Receiver;
use eframe::egui::{self, RichText};
use library::{SmartList, SortColumn, Source, TrackId};

use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::ui::theme;

/// What an imported folder becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportMode {
    /// Tracks in the collection only.
    Collection,
    /// Also shown in the folder view of the sidebar.
    #[default]
    FolderView,
    /// Folder view and mirrored as crates that stay connected.
    Mirror,
}

/// State of the library windows.
#[derive(Default)]
pub struct LibraryWindows {
    /// Smart playlist being edited.
    pub smart: Option<SmartList>,
    /// Folder picked for import, waiting for the mode.
    pub import: Option<(PathBuf, ImportMode)>,
    /// Modes of running imports.
    pub import_modes: Vec<(PathBuf, ImportMode)>,
    /// Duplicates window.
    pub dupes: Option<Dupes>,
}

/// Duplicates window.
pub struct Dupes {
    fingerprint: bool,
    rx: Option<Receiver<Vec<Vec<TrackId>>>>,
    groups: Vec<Vec<TrackId>>,
    keep: Vec<TrackId>,
}

const SORTS: [(SortColumn, &str); 12] = [
    (SortColumn::Index, "–"),
    (SortColumn::Added, "Hinzugefügt"),
    (SortColumn::LastPlayed, "Zuletzt gespielt"),
    (SortColumn::Plays, "Gespielt"),
    (SortColumn::Rating, "Bewertung"),
    (SortColumn::Bpm, "BPM"),
    (SortColumn::Key, "Tonart"),
    (SortColumn::Title, "Titel"),
    (SortColumn::Artist, "Artist"),
    (SortColumn::Year, "Jahr"),
    (SortColumn::Genre, "Genre"),
    (SortColumn::Duration, "Länge"),
];

impl CrateDeckApp {
    /// Open the smart playlist editor (`None` = new one).
    pub fn open_smart_editor(&mut self, id: Option<u64>, folder: Option<u64>) {
        let m = id
            .and_then(|i| self.library.smart(i).cloned())
            .unwrap_or_else(|| SmartList {
                name: tr("Neue Smart Playlist").to_string(),
                folder,
                rules: self.browser.query.trim().to_string(),
                ascending: true,
                ..Default::default()
            });
        self.lib_windows.smart = Some(m);
    }

    /// Ask for the import mode of a picked folder.
    pub fn ask_import_mode(&mut self, folder: PathBuf) {
        self.lib_windows.import = Some((folder, self.cfg.import_mode()));
    }

    /// The import of `folder` is done: apply its mode.
    pub fn apply_import_mode(&mut self, folder: &std::path::Path) {
        let pos = self
            .lib_windows
            .import_modes
            .iter()
            .position(|(f, _)| f == folder);
        let mode = pos
            .map(|i| self.lib_windows.import_modes.remove(i).1)
            .unwrap_or_default();
        let r = match mode {
            ImportMode::Collection => self.library.set_folder_view(folder, false),
            ImportMode::FolderView => self.library.set_folder_view(folder, true),
            ImportMode::Mirror => self
                .library
                .set_folder_view(folder, true)
                .and_then(|_| self.library.mirror_as_crates(folder).map(|_| ())),
        };
        if let Err(e) = r {
            self.set_status(e.to_string(), true);
        }
    }

    /// Save tracks as M3U8 (asks for the file).
    pub fn export_m3u8(&mut self, name: &str, ids: &[TrackId]) {
        let Some(p) = rfd::FileDialog::new()
            .add_filter("M3U8", &["m3u8"])
            .set_file_name(format!("{}.m3u8", safe_name(name)))
            .save_file()
        else {
            return;
        };
        let text = library::formats::m3u8(&self.library, ids);
        self.saved(std::fs::write(&p, text), &p);
    }

    /// Save lists (or the whole library) as rekordbox XML.
    pub fn export_rekordbox(&mut self, lists: Option<Vec<u64>>) {
        let Some(p) = rfd::FileDialog::new()
            .add_filter("rekordbox XML", &["xml"])
            .set_file_name("CrateDeck rekordbox.xml")
            .save_file()
        else {
            return;
        };
        let text = library::formats::rekordbox_xml(&self.library, lists.as_deref());
        self.saved(std::fs::write(&p, text), &p);
    }

    fn saved(&mut self, r: std::io::Result<()>, p: &std::path::Path) {
        match r {
            Ok(()) => self.set_status(tf!("Gespeichert: {}", "Saved: {}", p.display()), false),
            Err(e) => self.set_status(
                tf!("Speichern fehlgeschlagen: {e}", "Saving failed: {e}"),
                true,
            ),
        }
    }

    /// Open the duplicates window and search in the background.
    pub fn open_duplicates(&mut self, fingerprint: bool) {
        let tracks = self.library.tracks().to_vec();
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(library::dupes::find_duplicates(&tracks, fingerprint));
        });
        self.lib_windows.dupes = Some(Dupes {
            fingerprint,
            rx: Some(rx),
            groups: Vec::new(),
            keep: Vec::new(),
        });
    }
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect()
}

/// Draw the open library windows.
pub fn windows(app: &mut CrateDeckApp, ctx: &egui::Context) {
    smart_editor(app, ctx);
    import_mode(app, ctx);
    duplicates(app, ctx);
}

fn smart_editor(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(mut m) = app.lib_windows.smart.take() else {
        return;
    };
    let mut open = true;
    let mut cancel = false;
    let mut done = false;
    let new = m.id == 0;
    egui::Window::new(tr("Smart Playlist"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            egui::Grid::new("smart_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label(tr("Name"));
                    ui.text_edit_singleline(&mut m.name);
                    ui.end_row();
                    ui.label(tr("Regeln"));
                    ui.add(
                        egui::TextEdit::singleline(&mut m.rules)
                            .hint_text("genre:techno bpm:124-128 rating:>=4")
                            .desired_width(320.0),
                    );
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut m.match_any, false, tr("alle Regeln"));
                        ui.radio_value(&mut m.match_any, true, tr("eine Regel genügt"));
                    });
                    ui.end_row();
                    ui.label(tr("Sortierung"));
                    ui.horizontal(|ui| {
                        let cur = m.sort.unwrap_or(SortColumn::Index);
                        let name = SORTS
                            .iter()
                            .find(|(c, _)| *c == cur)
                            .map(|(_, n)| tr(n))
                            .unwrap_or("–");
                        egui::ComboBox::from_id_salt("smart_sort")
                            .selected_text(name)
                            .show_ui(ui, |ui| {
                                for (c, n) in SORTS {
                                    let v = (c != SortColumn::Index).then_some(c);
                                    ui.selectable_value(&mut m.sort, v, tr(n));
                                }
                            });
                        ui.checkbox(&mut m.ascending, tr("aufsteigend"));
                    });
                    ui.end_row();
                    ui.label(tr("Höchstens"));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut m.limit).range(0..=10_000));
                        ui.label(
                            RichText::new(tr("Tracks (0 = alle)"))
                                .size(11.5)
                                .color(theme::TEXT_DIM),
                        );
                    });
                    ui.end_row();
                });
            let q = library::search::parse(&m.rules);
            for w in &q.warnings {
                ui.label(RichText::new(format!("⚠ {w}")).color(theme::RED));
            }
            let ctx = library::search::MatchCtx {
                now_secs: library::now_secs(),
                ..Default::default()
            };
            let n = app
                .library
                .tracks()
                .iter()
                .filter(|t| {
                    if m.match_any {
                        q.matches_any(t, &ctx)
                    } else {
                        q.matches(t, &ctx)
                    }
                })
                .count();
            let n = if m.limit > 0 { n.min(m.limit) } else { n };
            ui.label(
                RichText::new(tf!(
                    "{n} Tracks passen gerade",
                    "{n} tracks match right now"
                ))
                .color(theme::TEXT_DIM),
            );
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(tr("Speichern")).clicked() {
                    done = true;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    cancel = true;
                }
            });
        });
    if done {
        if m.name.trim().is_empty() {
            m.name = tr("Smart Playlist").to_string();
        }
        let r = if new {
            app.library.create_smart(m).map(Some)
        } else {
            app.library.update_smart(m).map(|_| None)
        };
        match r {
            Ok(Some(id)) => {
                app.browser.source = Source::Smart(id);
                app.samples.show = false;
                app.automix.show = false;
            }
            Ok(None) => {}
            Err(e) => app.set_status(e.to_string(), true),
        }
    } else if open && !cancel {
        app.lib_windows.smart = Some(m);
    }
}

fn import_mode(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some((folder, mut mode)) = app.lib_windows.import.take() else {
        return;
    };
    let mut open = true;
    let mut cancel = false;
    let mut go = false;
    egui::Window::new(tr("Ordner importieren"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(folder.display().to_string()).strong());
            ui.add_space(4.0);
            ui.radio_value(&mut mode, ImportMode::Collection, tr("Nur in die Sammlung"));
            ui.radio_value(
                &mut mode,
                ImportMode::FolderView,
                tr("Sammlung und Ordneransicht (Standard)"),
            );
            ui.radio_value(
                &mut mode,
                ImportMode::Mirror,
                tr("Zusätzlich als Crates spiegeln (bleiben mit dem Ordner verbunden)"),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Importieren")).clicked() {
                    go = true;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    cancel = true;
                }
            });
        });
    if go {
        app.cfg.set_import_mode(mode);
        app.set_status(
            tf!("Importiere {} …", "Importing {} …", folder.display()),
            false,
        );
        app.lib_windows.import_modes.push((folder.clone(), mode));
        crate::workers::spawn_import(folder, app.tx.clone(), ctx.clone());
    } else if open && !cancel {
        app.lib_windows.import = Some((folder, mode));
    }
}

fn duplicates(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(mut d) = app.lib_windows.dupes.take() else {
        return;
    };
    if let Some(rx) = &d.rx {
        if let Ok(g) = rx.try_recv() {
            d.keep = g.iter().map(|g| best_of(app, g)).collect();
            d.groups = g;
            d.rx = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    let mut open = true;
    let mut merge: Vec<usize> = Vec::new();
    let mut refresh = None;
    egui::Window::new(tr("Duplikate"))
        .open(&mut open)
        .default_size([640.0, 420.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut fp = d.fingerprint;
                if ui
                    .checkbox(&mut fp, tr("Lautheit vergleichen (leichter Fingerabdruck)"))
                    .changed()
                {
                    refresh = Some(fp);
                }
                if d.rx.is_some() {
                    ui.spinner();
                } else {
                    ui.label(tf!(
                        "{} Gruppen",
                        "{} groups",
                        d.groups.len()
                    ));
                }
            });
            ui.label(
                RichText::new(tr(
                    "Gleicher Titel und Artist (ohne „Original Mix“ u. ä.), Länge ±2 s. Behalten wird der gewählte Track; Listeneinträge, Cues, Bewertung und Plays gehen auf ihn über.",
                ))
                .size(11.5)
                .color(theme::TEXT_DIM),
            );
            ui.separator();
            if !d.groups.is_empty() && d.rx.is_none() {
                if ui.button(tr("Alle Gruppen zusammenführen")).clicked() {
                    merge = (0..d.groups.len()).collect();
                }
                ui.add_space(4.0);
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (gi, g) in d.groups.iter().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for id in g {
                            let Some(t) = app.library.get(*id) else {
                                continue;
                            };
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut d.keep[gi], *id, t.display_name());
                                ui.label(
                                    RichText::new(format!(
                                        "{}:{:02} · {} · {}★ · {}× · {}",
                                        (t.duration as u64) / 60,
                                        (t.duration as u64) % 60,
                                        if t.bitrate > 0 {
                                            format!("{} kbps", t.bitrate)
                                        } else {
                                            t.file_format.clone()
                                        },
                                        t.rating,
                                        t.play_count,
                                        t.path.display()
                                    ))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                                );
                            });
                        }
                        if ui.small_button(tr("Zusammenführen")).clicked() {
                            merge.push(gi);
                        }
                    });
                }
            });
        });
    if let Some(fp) = refresh {
        app.open_duplicates(fp);
        return;
    }
    if !merge.is_empty() {
        let mut n = 0;
        for gi in merge.iter().rev() {
            let keep = d.keep[*gi];
            let others: Vec<TrackId> = d.groups[*gi].clone();
            if app.library.merge_duplicates(keep, &others).is_ok() {
                n += others.len() - 1;
                // The Automix queue in memory follows too.
                library::dupes::retarget(&mut app.automix.queue, &others, keep);
                library::dupes::retarget(&mut app.automix.played, &others, keep);
            }
            d.groups.remove(*gi);
            d.keep.remove(*gi);
        }
        app.set_status(
            tf!("{n} Duplikate zusammengeführt", "{n} duplicates merged"),
            false,
        );
    }
    if open {
        app.lib_windows.dupes = Some(d);
    }
}

/// Default to keep: most cues, then best bitrate, then most plays.
fn best_of(app: &CrateDeckApp, g: &[TrackId]) -> TrackId {
    g.iter()
        .copied()
        .max_by_key(|id| {
            app.library.get(*id).map_or((0, 0, 0), |t| {
                (
                    t.hot_cues.iter().filter(|c| c.is_some()).count(),
                    t.bitrate,
                    t.play_count,
                )
            })
        })
        .unwrap_or(g[0])
}
