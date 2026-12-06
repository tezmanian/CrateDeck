//! Sidebar of the library: collection, history with its sessions, samples,
//! Automix, the music folders as on disk, and playlists, crates and smart
//! playlists in nested folders.

use eframe::egui::{self, vec2, Align, Layout, RichText, Stroke};
use library::organize::FolderNode;
use library::{ListKind, SortColumn, Source, TrackId};

use super::{theme, widgets};
use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// Dragged item of the sidebar (a list or a folder).
#[derive(Debug, Clone, Copy)]
pub enum SideDrag {
    /// Playlist, crate or smart playlist.
    List(u64),
    /// Playlist folder.
    Folder(u64),
}

fn select(app: &mut CrateDeckApp, src: Source) {
    app.browser.source = src;
    app.samples.show = false;
    app.automix.show = false;
    if matches!(src, Source::History | Source::List(_) | Source::Session(_)) {
        app.browser.sort = SortColumn::Index;
        app.browser.ascending = true;
    }
}

fn entry(app: &mut CrateDeckApp, ui: &mut egui::Ui, src: Source, label: String) -> egui::Response {
    let selected = app.browser.source == src && !app.samples.show && !app.automix.show;
    let resp = ui.add_sized(
        vec2(ui.available_width(), 20.0),
        egui::SelectableLabel::new(selected, label),
    );
    if resp.clicked() {
        select(app, src);
    }
    resp
}

/// Highlight a drop target and take dropped tracks (the selection) or
/// sidebar items.
fn drop_target(
    app: &mut CrateDeckApp,
    ui: &egui::Ui,
    resp: &egui::Response,
    list: Option<u64>,
    folder: Option<u64>,
) {
    let tracks = egui::DragAndDrop::has_payload_of_type::<TrackId>(ui.ctx());
    let side = egui::DragAndDrop::has_payload_of_type::<SideDrag>(ui.ctx());
    if (tracks && list.is_some() || side && folder.is_some()) && resp.contains_pointer() {
        ui.painter().rect_stroke(
            resp.rect,
            3.0,
            Stroke::new(1.5_f32, theme::LOOP),
            egui::StrokeKind::Inside,
        );
    }
    if let (Some(l), Some(t)) = (list, resp.dnd_release_payload::<TrackId>()) {
        let ids = app.action_targets(*t);
        app.add_to_list(l, &ids);
    }
    if let Some(d) = resp.dnd_release_payload::<SideDrag>() {
        let target = folder.or(list.and_then(|l| app.library.list(l).and_then(|x| x.folder)));
        match *d {
            SideDrag::List(id) => {
                let _ = app.library.move_to_folder(id, target);
            }
            SideDrag::Folder(id) if Some(id) != target => {
                let _ = app.library.move_folder(id, target);
            }
            SideDrag::Folder(_) => {}
        }
    }
}

/// The sidebar.
pub fn sidebar(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .id_salt("sidebar")
        .show(ui, |ui| {
            widgets::caption(ui, tr("BIBLIOTHEK"));
            let n = app.library.len();
            entry(
                app,
                ui,
                Source::Collection,
                tf!("♫ Sammlung ({n})", "♫ Collection ({n})"),
            );
            history(app, ui);
            let sn = app.samples.list.len();
            if ui
                .add_sized(
                    vec2(ui.available_width(), 20.0),
                    egui::SelectableLabel::new(
                        app.samples.show,
                        tf!("♪ Samples ({sn})", "♪ Samples ({sn})"),
                    ),
                )
                .clicked()
            {
                app.samples.show = true;
                app.automix.show = false;
            }
            super::automix_ui::sidebar_entry(app, ui);
            ui.add_space(6.0);
            folders(app, ui);
            ui.add_space(6.0);
            lists(app, ui);
        });
}

/// History with its sessions.
fn history(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let hn = app.library.history().len();
    let r = entry(
        app,
        ui,
        Source::History,
        tf!("⟲ Verlauf ({hn})", "⟲ History ({hn})"),
    );
    r.context_menu(|ui| {
        if ui.button(tr("Neue Sitzung beginnen")).clicked() {
            let _ = app.library.start_new_session();
            app.set_status(tr("Die nächsten Tracks bilden eine neue Sitzung"), false);
            ui.close_menu();
        }
    });
    let sessions = app.library.sessions();
    if sessions.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(
        RichText::new(tf!("Sitzungen ({})", "Sessions ({})", sessions.len())).size(12.0),
    )
    .id_salt("sessions")
    .show(ui, |ui| {
        for s in sessions.iter().take(50) {
            let mins = (s.end_ms - s.start_ms) / 60_000;
            let label = format!(
                "{}  {} · {}",
                library::backup::stamp_of(s.start_ms / 1000)[..16].replace('_', " "),
                tf!("{} Tr.", "{} tr.", s.entries.len()),
                tf!("{}:{:02} h", "{}:{:02} h", mins / 60, mins % 60),
            );
            let r = entry(app, ui, Source::Session(s.start_ms), label);
            r.context_menu(|ui| {
                if ui.button(tr("Als Playlist speichern")).clicked() {
                    let name = tf!(
                        "Set {}",
                        "Set {}",
                        library::backup::date_of(s.start_ms / 1000)
                    );
                    if let Ok(Some(id)) = app.library.session_to_playlist(s.start_ms, &name) {
                        app.set_status(
                            tf!("Playlist „{name}“ angelegt", "Playlist “{name}” created"),
                            false,
                        );
                        select(app, Source::List(id));
                    }
                    ui.close_menu();
                }
                if ui.button(tr("Tracklist als Text exportieren …")).clicked() {
                    let text = app.library.session_text(s.start_ms);
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter(tr("Text"), &["txt"])
                        .set_file_name(format!(
                            "Tracklist {}.txt",
                            library::backup::date_of(s.start_ms / 1000)
                        ))
                        .save_file()
                    {
                        match std::fs::write(&p, text) {
                            Ok(()) => app.set_status(
                                tf!("Gespeichert: {}", "Saved: {}", p.display()),
                                false,
                            ),
                            Err(e) => app.set_status(e.to_string(), true),
                        }
                    }
                    ui.close_menu();
                }
                if ui.button(tr("Tracklist kopieren")).clicked() {
                    ui.ctx().copy_text(app.library.session_text(s.start_ms));
                    ui.close_menu();
                }
            });
        }
    });
}

/// The music folders as on disk.
fn folders(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let tree = app.library.folder_tree();
    if tree.is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        widgets::caption(ui, tr("ORDNER"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .checkbox(&mut app.browser.folder_recursive, tr("inkl. Unterordner"))
                .changed()
            {
                if let Source::Folder(k, _) = app.browser.source {
                    app.browser.source = Source::Folder(k, app.browser.folder_recursive);
                }
            }
        });
    });
    for node in &tree {
        folder_node(app, ui, node);
    }
}

fn folder_node(app: &mut CrateDeckApp, ui: &mut egui::Ui, n: &FolderNode) {
    let rec = app.browser.folder_recursive;
    let src = Source::Folder(n.key, rec);
    let selected =
        matches!(app.browser.source, Source::Folder(k, _) if k == n.key) && !app.samples.show;
    let off = app.drives.now.offline.iter().any(|r| n.path.starts_with(r));
    let label = format!("{}{} ({})", if off { "⏏ " } else { "" }, n.name, n.count);
    if n.children.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            let r = ui.add_sized(
                vec2(ui.available_width(), 20.0),
                egui::SelectableLabel::new(selected, label),
            );
            if r.clicked() {
                select(app, src);
            }
            folder_menu(app, &r, n);
        });
        return;
    }
    let id = ui.make_persistent_id(("music_folder", n.key));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
        .show_header(ui, |ui| {
            let r = ui.add_sized(
                vec2(ui.available_width(), 20.0),
                egui::SelectableLabel::new(selected, label),
            );
            if r.clicked() {
                select(app, src);
            }
            folder_menu(app, &r, n);
        })
        .body(|ui| {
            for c in &n.children {
                folder_node(app, ui, c);
            }
        });
}

fn folder_menu(app: &mut CrateDeckApp, r: &egui::Response, n: &FolderNode) {
    r.context_menu(|ui| {
        if ui.button(tr("Als Crates spiegeln")).clicked() {
            match app.library.mirror_as_crates(&n.path) {
                Ok(k) => app.set_status(
                    tf!(
                        "{k} Crates aus „{}“ angelegt",
                        "{k} crates made from “{}”",
                        n.name
                    ),
                    false,
                ),
                Err(e) => app.set_status(e.to_string(), true),
            }
            ui.close_menu();
        }
        if app.library.folder_view_roots().contains(&n.path)
            && ui.button(tr("Aus der Ordneransicht nehmen")).clicked()
        {
            let _ = app.library.set_folder_view(&n.path, false);
            ui.close_menu();
        }
    });
}

/// Playlists, crates, smart playlists in folders.
fn lists(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let r = ui
        .horizontal(|ui| {
            widgets::caption(ui, tr("PLAYLISTS & CRATES"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button("+", |ui| new_menu(app, ui, None));
            });
        })
        .response;
    // Dropping a list or folder on the caption moves it to the top level.
    if let Some(d) = r.dnd_release_payload::<SideDrag>() {
        match *d {
            SideDrag::List(id) => {
                let _ = app.library.move_to_folder(id, None);
            }
            SideDrag::Folder(id) => {
                let _ = app.library.move_folder(id, None);
            }
        }
    }
    level(app, ui, None);
}

fn new_menu(app: &mut CrateDeckApp, ui: &mut egui::Ui, folder: Option<u64>) {
    for (kind, label) in [
        (ListKind::Playlist, tr("Neue Playlist")),
        (ListKind::Crate, tr("Neue Crate")),
    ] {
        if ui.button(label).clicked() {
            if let Ok(id) = app.library.create_list(label, kind) {
                let _ = app.library.move_to_folder(id, folder);
                app.browser.renaming = Some((id, label.to_string()));
                select(app, Source::List(id));
            }
            ui.close_menu();
        }
    }
    if ui.button(tr("Neue Smart Playlist …")).clicked() {
        app.open_smart_editor(None, folder);
        ui.close_menu();
    }
    if ui.button(tr("Neuer Ordner")).clicked() {
        if let Ok(id) = app.library.create_list_folder(tr("Neuer Ordner"), folder) {
            app.browser.renaming = Some((id, tr("Neuer Ordner").to_string()));
        }
        ui.close_menu();
    }
}

/// Rename field shown in place of an entry. Returns true while renaming.
fn renaming(app: &mut CrateDeckApp, ui: &mut egui::Ui, id: u64, folder: bool) -> bool {
    let Some((rid, name)) = app.browser.renaming.as_mut() else {
        return false;
    };
    if *rid != id {
        return false;
    }
    let r = ui.text_edit_singleline(name);
    r.request_focus();
    if r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let (rid, name) = app.browser.renaming.take().unwrap_or_default();
        let _ = if folder {
            app.library.rename_list_folder(rid, name.trim())
        } else if app.library.smart(rid).is_some() {
            let mut m = app.library.smart(rid).cloned().unwrap_or_default();
            m.name = name.trim().to_string();
            app.library.update_smart(m)
        } else {
            app.library.rename_list(rid, name.trim())
        };
    }
    true
}

fn level(app: &mut CrateDeckApp, ui: &mut egui::Ui, parent: Option<u64>) {
    let mut subs: Vec<library::ListFolder> = app
        .library
        .list_folders()
        .iter()
        .filter(|f| f.parent == parent)
        .cloned()
        .collect();
    subs.sort_by_key(|f| f.sort);
    for f in subs {
        if renaming(app, ui, f.id, true) {
            continue;
        }
        let id = ui.make_persistent_id(("list_folder", f.id));
        let state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
        state
            .show_header(ui, |ui| {
                let r = ui.add(
                    egui::Label::new(RichText::new(format!("📁 {}", f.name)).strong())
                        .sense(egui::Sense::click_and_drag()),
                );
                if r.drag_started() {
                    r.dnd_set_drag_payload(SideDrag::Folder(f.id));
                }
                drop_target(app, ui, &r, None, Some(f.id));
                r.context_menu(|ui| {
                    new_menu(app, ui, Some(f.id));
                    ui.separator();
                    if ui.button(tr("Umbenennen")).clicked() {
                        app.browser.renaming = Some((f.id, f.name.clone()));
                        ui.close_menu();
                    }
                    if ui.button(tr("Nach oben schieben")).clicked() {
                        let prev = app
                            .library
                            .list_folders()
                            .iter()
                            .filter(|x| x.parent == f.parent && x.sort < f.sort)
                            .max_by_key(|x| x.sort)
                            .map(|x| x.id);
                        if let Some(p) = prev {
                            let _ = app.library.reorder_folder(f.id, p);
                        }
                        ui.close_menu();
                    }
                    if ui.button(tr("Ordner löschen (Inhalt bleibt)")).clicked() {
                        let _ = app.library.delete_list_folder(f.id);
                        ui.close_menu();
                    }
                });
            })
            .body(|ui| level(app, ui, Some(f.id)));
    }
    // Lists of this level.
    let lists: Vec<library::TrackList> = app
        .library
        .lists()
        .iter()
        .filter(|l| l.folder == parent)
        .cloned()
        .collect();
    for l in lists {
        if renaming(app, ui, l.id, false) {
            continue;
        }
        let icon = match (l.kind, l.linked.is_some()) {
            (ListKind::Playlist, _) => "☰",
            (ListKind::Crate, true) => "↻",
            (ListKind::Crate, false) => "▣",
        };
        let resp = entry(
            app,
            ui,
            Source::List(l.id),
            format!("{icon} {} ({})", l.name, l.tracks.len()),
        );
        let resp = resp.interact(egui::Sense::click_and_drag());
        if resp.drag_started() && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
            resp.dnd_set_drag_payload(SideDrag::List(l.id));
        }
        drop_target(app, ui, &resp, Some(l.id), None);
        let resp = if let Some(dir) = &l.linked {
            resp.on_hover_text(tf!(
                "Mit dem Ordner verbunden: {} – neue Dateien kommen dazu",
                "Connected to the folder {} – new files are added",
                dir.display()
            ))
        } else {
            resp
        };
        resp.context_menu(|ui| list_menu(app, ui, &l));
    }
    // Smart playlists of this level.
    let smart: Vec<library::SmartList> = app
        .library
        .smart_lists()
        .iter()
        .filter(|m| m.folder == parent)
        .cloned()
        .collect();
    for m in smart {
        if renaming(app, ui, m.id, false) {
            continue;
        }
        let resp = entry(app, ui, Source::Smart(m.id), format!("⚡ {}", m.name))
            .interact(egui::Sense::click_and_drag())
            .on_hover_text(format!("{}: {}", tr("Smart Playlist"), m.rules));
        if resp.drag_started() {
            resp.dnd_set_drag_payload(SideDrag::List(m.id));
        }
        resp.context_menu(|ui| {
            if ui.button(tr("Regeln bearbeiten …")).clicked() {
                app.open_smart_editor(Some(m.id), m.folder);
                ui.close_menu();
            }
            if ui.button(tr("Umbenennen")).clicked() {
                app.browser.renaming = Some((m.id, m.name.clone()));
                ui.close_menu();
            }
            if ui.button(tr("Als M3U8 exportieren …")).clicked() {
                let ids = app.library.source_ids(Source::Smart(m.id));
                app.export_m3u8(&m.name, &ids);
                ui.close_menu();
            }
            if ui.button(tr("Löschen")).clicked() {
                let _ = app.library.delete_smart(m.id);
                if app.browser.source == Source::Smart(m.id) {
                    app.browser.source = Source::Collection;
                }
                ui.close_menu();
            }
        });
    }
}

fn list_menu(app: &mut CrateDeckApp, ui: &mut egui::Ui, l: &library::TrackList) {
    let (id, name) = (l.id, l.name.clone());
    if ui.button(tr("Playlist an Automix senden")).clicked() {
        let ids = app.library.source_ids(Source::List(id));
        let n = app.automix_add(&ids, false);
        app.set_status(
            tf!(
                "{} Tracks aus „{name}“ in der Automix-Liste",
                "{} tracks from “{name}” added to Automix",
                n
            ),
            false,
        );
        ui.close_menu();
    }
    if ui.button(tr("Stems für alle Tracks berechnen")).clicked() {
        let ids = app.library.source_ids(Source::List(id));
        app.stems_for(&ids);
        ui.close_menu();
    }
    if ui.button(tr("Als M3U8 exportieren …")).clicked() {
        app.export_m3u8(&name, &l.tracks);
        ui.close_menu();
    }
    if ui.button(tr("Als rekordbox-XML exportieren …")).clicked() {
        app.export_rekordbox(Some(vec![id]));
        ui.close_menu();
    }
    if l.linked.is_some() && ui.button(tr("Verbindung zum Ordner lösen")).clicked() {
        let _ = app.library.unlink_crate(id);
        ui.close_menu();
    }
    if ui.button(tr("Umbenennen")).clicked() {
        app.browser.renaming = Some((id, name.clone()));
        ui.close_menu();
    }
    if l.folder.is_some() && ui.button(tr("Aus dem Ordner nehmen")).clicked() {
        let _ = app.library.move_to_folder(id, None);
        ui.close_menu();
    }
    if ui.button(tr("Löschen")).clicked() {
        let _ = app.library.delete_list(id);
        if app.browser.source == Source::List(id) {
            app.browser.source = Source::Collection;
        }
        ui.close_menu();
    }
}

/// Library sidebar by keys, MIDI or scripts: the previous (−1) or next (+1)
/// source in the order Collection, History, then the lists.
pub fn step(app: &mut CrateDeckApp, dir: i32) {
    let mut order = vec![Source::Collection, Source::History];
    order.extend(app.library.lists().iter().map(|l| Source::List(l.id)));
    let cur = order
        .iter()
        .position(|s| *s == app.browser.source)
        .unwrap_or(0) as i32;
    let next = (cur + dir.signum()).clamp(0, order.len() as i32 - 1) as usize;
    select(app, order[next]);
}
