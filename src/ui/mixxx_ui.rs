//! Settings → MIDI: import a Mixxx mapping (with the coverage report first)
//! and export the active mapping as a Mixxx mapping (with the list of what
//! gets lost and the licence note first).

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use midi::mixxx::{self, Coverage, Imported};
use midi::Mapping;

use super::theme;
use crate::app::CrateDeckApp;
use crate::config;
use crate::i18n::{is_en, tr};

/// Import waiting for the user's decision.
pub struct Review {
    imported: Imported,
    xml_path: PathBuf,
    /// Trial run of the scripts (init and every script function once).
    probe: Option<mixxx_script::probe::ProbeResult>,
}

/// Export waiting for the user's decision.
pub struct ExportAsk {
    mapping: Mapping,
    losses: Vec<String>,
}

/// State of import and export.
#[derive(Default)]
pub struct MixxxState {
    review: Option<Review>,
    export: Option<ExportAsk>,
    update: Option<UpdateUi>,
}

/// "Mappings aus Mixxx laden …".
struct UpdateUi {
    tag: String,
    stage: Stage,
    rx: Option<crossbeam_channel::Receiver<UpdateMsg>>,
}

enum Stage {
    /// Waiting for the user's confirmation.
    Ask,
    /// Downloading and checking.
    Busy(String),
    /// The list.
    List {
        items: Vec<(crate::mixxx_update::Candidate, bool)>,
        only_changed: bool,
    },
    Failed(String),
}

enum UpdateMsg {
    Latest(String),
    Progress(String),
    Done(Vec<crate::mixxx_update::Candidate>),
    Failed(String),
}

/// Fetch the release in the background: download, unpack `res/controllers`
/// only, check every mapping with the trial run.
fn start_download(tag: String, tx: crossbeam_channel::Sender<UpdateMsg>) {
    use crate::mixxx_update as up;
    std::thread::spawn(move || {
        let run = || -> Result<Vec<up::Candidate>, String> {
            if !up::valid_tag(&tag) {
                return Err(tr("Ungültige Versionsnummer").to_string());
            }
            let dir = up::source_dir().join(&tag);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let zip = dir.join("source.zip");
            let _ = tx.send(UpdateMsg::Progress(
                tr("Lade den Quelltext von GitHub …").to_string(),
            ));
            let sha = up::download(&up::zip_url(&tag), &zip)?;
            let ctl = dir.join("controllers");
            let _ = std::fs::remove_dir_all(&ctl);
            std::fs::create_dir_all(&ctl).map_err(|e| e.to_string())?;
            let _ = tx.send(UpdateMsg::Progress(
                tr("Entpacke res/controllers …").to_string(),
            ));
            let n = up::extract_controllers(&zip, &ctl)?;
            let _ = std::fs::remove_file(&zip);
            if n == 0 {
                return Err(tr("Keine Controller-Mappings im Archiv").to_string());
            }
            let mut st = up::load_state();
            st.tag = tag.clone();
            st.sha256 = sha;
            up::save_state(&st)?;
            let _ = tx.send(UpdateMsg::Progress(
                tr("Prüfe die Mappings (Probelauf) …").to_string(),
            ));
            Ok(up::scan(&ctl, &st.taken, is_en()))
        };
        let _ = tx.send(match run() {
            Ok(v) => UpdateMsg::Done(v),
            Err(e) => UpdateMsg::Failed(e),
        });
    });
}

/// Folder of the imported Mixxx mappings.
pub fn import_dir() -> PathBuf {
    config::config_dir().join("midi").join("mixxx")
}

/// File-name safe version of a name.
fn safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "mapping".into()
    } else {
        s
    }
}

/// The mappings imported from Mixxx (lowest priority when a device is
/// recognised: own mappings, then the bundled ones, then these).
pub fn imported_mappings() -> Vec<(String, Mapping)> {
    let Ok(rd) = std::fs::read_dir(import_dir()) else {
        return Vec::new();
    };
    let mut v: Vec<(String, Mapping)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path().join("mapping.toml");
            let mut m = Mapping::load(&p).ok()?;
            m.base_dir = Some(e.path());
            Some((format!("mixxx-{}.toml", e.file_name().to_string_lossy()), m))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// Read a `*.midi.xml` and prepare the report.
fn load(path: &Path) -> Result<Review, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let preset = mixxx::parse_xml(&text).map_err(|e| e.to_string())?;
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    // The scripts run sandboxed with time and memory limits; a broken one
    // only ends up in the report.
    let probe = if preset.scripts.is_empty() {
        None
    } else {
        mixxx_script::probe::probe(&text, move |n| std::fs::read_to_string(dir.join(n)).ok()).ok()
    };
    let mut imported = mixxx::import(&preset);
    if let Some(p) = &probe {
        let err = p.init_error.clone().or_else(|| {
            p.handlers_failed
                .first()
                .map(|h| format!("{}: {}", h.0, h.1))
        });
        // The script layer is connected: entries by script count when the
        // trial run passed and every control they use is known.
        imported
            .coverage
            .apply_probe(p.passed(), err, &p.missing_controls);
    }
    Ok(Review {
        imported,
        xml_path: path.to_path_buf(),
        probe,
    })
}

/// Copy the XML and the script files next to it into the import folder and
/// write the translated mapping. Scripts are kept for the script layer.
fn accept(r: &Review) -> Result<PathBuf, String> {
    let dir = import_dir().join(safe(&r.imported.mapping.name));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let src_dir = r.xml_path.parent().unwrap_or(Path::new("."));
    if let Some(name) = r.xml_path.file_name() {
        std::fs::copy(&r.xml_path, dir.join(name)).map_err(|e| e.to_string())?;
    }
    if let Ok(text) = std::fs::read_to_string(&r.xml_path) {
        if let Ok(p) = mixxx::parse_xml(&text) {
            for f in p.scripts {
                let from = src_dir.join(&f.filename);
                if from.is_file() {
                    let to = dir.join(&f.filename);
                    if let Some(parent) = to.parent() {
                        std::fs::create_dir_all(parent).ok();
                    }
                    std::fs::copy(&from, &to).ok();
                }
            }
        }
    }
    let mut mapping = r.imported.mapping.clone();
    // Mappings with scripts run them (own thread) when the controller connects.
    let has_scripts = std::fs::read_to_string(&r.xml_path)
        .ok()
        .and_then(|t| mixxx::parse_xml(&t).ok())
        .is_some_and(|p| !p.scripts.is_empty());
    if has_scripts {
        mapping.mixxx_xml = r
            .xml_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
    }
    mapping
        .save(&dir.join("mapping.toml"))
        .map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Buttons in the MIDI tab.
pub fn buttons(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr("Mappings aus Mixxx laden …"))
            .on_hover_text(tr(
                "Lädt nach Bestätigung eine Mixxx-Version von GitHub und bietet die enthaltenen MIDI-Mappings an",
            ))
            .clicked()
        {
            let st = crate::mixxx_update::load_state();
            app.midi.mixxx.update = Some(UpdateUi {
                tag: st.tag,
                stage: Stage::Ask,
                rx: None,
            });
        }
        if ui
            .button(tr("Mixxx-Mapping importieren …"))
            .on_hover_text(tr(
                "Liest eine .midi.xml aus Mixxx und zeigt vor dem Übernehmen, was davon in CrateDeck funktioniert",
            ))
            .clicked()
        {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Mixxx", &["xml"])
                .pick_file()
            {
                match load(&p) {
                    Ok(r) => app.midi.mixxx.review = Some(r),
                    Err(e) => app.set_status(format!("Mixxx: {e}"), true),
                }
            }
        }
        if ui
            .button(tr("Als Mixxx-Mapping exportieren …"))
            .on_hover_text(tr("Schreibt das aktive Mapping als Mixxx-XML (GPL-2.0-or-later)"))
            .clicked()
        {
            let m = app
                .midi
                .mapping
                .lock()
                .map(|m| m.clone())
                .unwrap_or_default();
            app.midi.mixxx.export = Some(ExportAsk {
                losses: mixxx::export::export(&m).losses,
                mapping: m,
            });
        }
    });
}

/// The update window.
fn update_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    use crate::mixxx_update as up;
    let Some(u) = app.midi.mixxx.update.as_mut() else {
        return;
    };
    if let Some(rx) = &u.rx {
        while let Ok(m) = rx.try_recv() {
            match m {
                UpdateMsg::Latest(t) => {
                    u.tag = t;
                    u.stage = Stage::Ask;
                }
                UpdateMsg::Progress(s) => u.stage = Stage::Busy(s),
                UpdateMsg::Done(v) => {
                    u.stage = Stage::List {
                        items: v.into_iter().map(|c| (c, false)).collect(),
                        only_changed: true,
                    }
                }
                UpdateMsg::Failed(e) => u.stage = Stage::Failed(e),
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    let mut close = false;
    let mut start = false;
    let mut find_latest = false;
    let mut take: Vec<(String, String)> = Vec::new();
    egui::Window::new(tr("Mappings aus Mixxx laden"))
        .collapsible(false)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| match &mut u.stage {
            Stage::Ask => {
                ui.label(tr(
                    "Das lädt den Quelltext einer Mixxx-Version von github.com (rund 100 MB) und entpackt nur den Ordner res/controllers. Die Mappings enthalten fremden Skriptcode; er läuft erst, wenn du ein Mapping übernimmst, und dann in einer abgeschotteten Umgebung mit Zeit- und Speichergrenze. Es wird nie automatisch geladen.",
                ));
                ui.horizontal(|ui| {
                    ui.label(tr("Version (Tag):"));
                    ui.text_edit_singleline(&mut u.tag);
                    if ui.button(tr("Neueste suchen")).clicked() {
                        find_latest = true;
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(up::valid_tag(&u.tag), egui::Button::new(tr("Laden")))
                        .clicked()
                    {
                        start = true;
                    }
                    if ui.button(tr("Abbrechen")).clicked() {
                        close = true;
                    }
                });
            }
            Stage::Busy(s) => {
                ui.label(s.as_str());
                ui.spinner();
            }
            Stage::Failed(e) => {
                ui.label(RichText::new(e.as_str()).color(theme::RED));
                if ui.button(tr("Schließen")).clicked() {
                    close = true;
                }
            }
            Stage::List { items, only_changed } => {
                ui.horizontal(|ui| {
                    ui.checkbox(only_changed, tr("nur neue und geänderte"));
                    if ui.button(tr("Alle sichtbaren wählen")).clicked() {
                        for (c, on) in items.iter_mut() {
                            if c.changed || !*only_changed {
                                *on = true;
                            }
                        }
                    }
                });
                egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                    for (c, on) in items.iter_mut() {
                        if *only_changed && !c.changed {
                            continue;
                        }
                        ui.checkbox(on, &c.name);
                        ui.label(RichText::new(&c.summary).size(10.5).color(theme::TEXT_DIM));
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button(tr("Übernehmen")).clicked() {
                        take = items
                            .iter()
                            .filter(|(_, on)| *on)
                            .map(|(c, _)| (c.file.clone(), c.hash.clone()))
                            .collect();
                        close = true;
                    }
                    if ui.button(tr("Abbrechen")).clicked() {
                        close = true;
                    }
                });
            }
        });
    if find_latest || start {
        let (tx, rx) = crossbeam_channel::unbounded();
        if find_latest {
            let t2 = tx.clone();
            std::thread::spawn(move || {
                let _ = t2.send(match up::latest_tag() {
                    Ok(t) => UpdateMsg::Latest(t),
                    Err(e) => UpdateMsg::Failed(e),
                });
            });
        } else {
            start_download(u.tag.clone(), tx);
        }
        u.rx = Some(rx);
        u.stage = Stage::Busy(tr("Bitte warten …").to_string());
    }
    if !take.is_empty() {
        let tag = u.tag.clone();
        let dir = up::source_dir().join(&tag).join("controllers");
        let mut st = up::load_state();
        let mut ok = 0;
        for (f, hash) in &take {
            let path = dir.join(f);
            match load(&path).and_then(|r| accept(&r).map(|_| r)) {
                Ok(_) => {
                    st.taken.insert(f.clone(), hash.clone());
                    ok += 1;
                }
                Err(e) => tracing::warn!("Mixxx-Mapping {f}: {e}"),
            }
        }
        let _ = up::save_state(&st);
        app.set_status(
            tf!(
                "{ok} Mixxx-Mappings übernommen (Version {tag})",
                "{ok} Mixxx mappings imported (version {tag})"
            ),
            false,
        );
    }
    if close {
        app.midi.mixxx.update = None;
    }
}

fn coverage_text(c: &Coverage) -> String {
    c.summary(is_en())
}

/// The review and export windows.
pub fn windows(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let mut accepted = None;
    let mut close_review = false;
    if let Some(r) = &app.midi.mixxx.review {
        egui::Window::new(tr("Mixxx-Mapping importieren"))
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let m = &r.imported.mapping;
                ui.label(RichText::new(&m.name).strong());
                ui.label(
                    RichText::new(tr("Community (Mixxx), ungetestet"))
                        .color(theme::CUE),
                );
                ui.label(RichText::new(&m.source).size(11.0).color(theme::TEXT_DIM));
                ui.separator();
                ui.label(coverage_text(&r.imported.coverage));
                if let Some(p) = &r.probe {
                    let text = match (&p.init_error, p.handlers_failed.first()) {
                        (None, None) => tf!(
                            "Probelauf der Skripte: bestanden ({} Funktionen)",
                            "Trial run of the scripts: passed ({} functions)",
                            p.handlers_ok
                        ),
                        (Some(e), _) => tf!(
                            "Probelauf der Skripte: fehlgeschlagen – {e}",
                            "Trial run of the scripts: failed – {e}"
                        ),
                        (None, Some((f, e))) => tf!(
                            "Probelauf der Skripte: {} Funktionen fehlerhaft, z. B. {f}: {e}",
                            "Trial run of the scripts: {} functions failed, e.g. {f}: {e}",
                            p.handlers_failed.len()
                        ),
                    };
                    ui.label(RichText::new(text).size(11.0).color(theme::TEXT_DIM));
                }
                if r.imported.coverage.script > 0 {
                    ui.label(
                        RichText::new(tr(
                            "Zuordnungen mit Skript (Jog, Shift, LEDs …) laufen erst mit der Skript-Schicht von CrateDeck; sie sind hier noch nicht aktiv.",
                        ))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                    );
                }
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for x in &r.imported.coverage.missing {
                        ui.label(
                            RichText::new(format!("{} – {}", x.what, x.reason))
                                .size(11.0)
                                .color(theme::TEXT_DIM),
                        );
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button(tr("Übernehmen")).clicked() {
                        accepted = Some(accept(r));
                        close_review = true;
                    }
                    if ui.button(tr("Abbrechen")).clicked() {
                        close_review = true;
                    }
                });
            });
    }
    if close_review {
        app.midi.mixxx.review = None;
    }
    match accepted {
        Some(Ok(dir)) => app.set_status(
            tf!(
                "Mixxx-Mapping übernommen: {}",
                "Mixxx mapping imported: {}",
                dir.display()
            ),
            false,
        ),
        Some(Err(e)) => app.set_status(format!("Mixxx: {e}"), true),
        None => {}
    }

    update_window(app, ctx);
    let mut done = false;
    let mut write: Option<Mapping> = None;
    if let Some(x) = &app.midi.mixxx.export {
        egui::Window::new(tr("Als Mixxx-Mapping exportieren"))
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if x.losses.is_empty() {
                    ui.label(tr("Alles aus diesem Mapping hat in Mixxx ein Gegenstück."));
                } else {
                    ui.label(tr("Das hat in Mixxx kein Gegenstück und fällt weg:"));
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        for l in &x.losses {
                            ui.label(RichText::new(l).size(11.0).color(theme::TEXT_DIM));
                        }
                    });
                }
                ui.label(
                    RichText::new(tr(
                        "Mit dem Export stimmst du zu, dass die Datei unter GPL-2.0-or-later steht (so kann sie bei Mixxx eingereicht werden).",
                    ))
                    .size(11.0)
                    .color(theme::CUE),
                );
                ui.horizontal(|ui| {
                    if ui.button(tr("Exportieren …")).clicked() {
                        write = Some(x.mapping.clone());
                        done = true;
                    }
                    if ui.button(tr("Abbrechen")).clicked() {
                        done = true;
                    }
                });
            });
    }
    if done {
        app.midi.mixxx.export = None;
    }
    if let Some(m) = write {
        if let Some(p) = rfd::FileDialog::new()
            .set_file_name(format!("{}.midi.xml", safe(&m.name)))
            .save_file()
        {
            let ex = mixxx::export::export(&m);
            let script = p.with_file_name(&ex.script_name);
            match std::fs::write(&p, &ex.xml).and_then(|()| std::fs::write(&script, &ex.script)) {
                Ok(()) => app.set_status(
                    tf!(
                        "Mixxx-Mapping geschrieben: {}",
                        "Mixxx mapping written: {}",
                        p.display()
                    ),
                    false,
                ),
                Err(e) => app.set_status(format!("Mixxx: {e}"), true),
            }
        }
    }
}
