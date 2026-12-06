//! Settings → MIDI: HID controllers (Native Instruments Traktor Kontrol and
//! others that do not speak MIDI).

use eframe::egui::{self, RichText};
use hid_ctl::hints::Access;

use super::theme;
use crate::app::CrateDeckApp;
use crate::hid_app::{Cmd, Status};
use crate::i18n::tr;

/// The block at the end of the MIDI tab.
pub fn section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.add_space(10.0);
    ui.separator();
    ui.label(RichText::new(tr("HID-Controller")).strong());
    ui.label(
        RichText::new(tr(
            "Geräte wie die Traktor-Kontrol-Serie (S2/S3/S4, Z1, F1) sprechen HID statt MIDI. \
             CrateDeck sucht alle 2 Sekunden und startet das passende Mixxx-HID-Mapping \
             (Mappings aus Mixxx laden … oder die Dateien nach „hid“ im Einstellungsordner \
             legen). Bildschirme der Geräte werden nicht unterstützt. Alle HID-Mappings sind \
             „Community, ungetestet“.",
        ))
        .color(theme::TEXT_DIM),
    );
    let Some(hid) = app.hid.as_ref() else {
        ui.label(RichText::new(tr("HID ist im Demo-Modus aus.")).color(theme::TEXT_DIM));
        return;
    };
    let st = hid.state();
    let mut enabled = app.cfg.hid.enabled;
    if ui
        .checkbox(&mut enabled, tr("HID-Controller suchen und starten"))
        .changed()
    {
        app.cfg.hid.enabled = enabled;
        hid.send(Cmd::Enable(enabled));
        if !app.demo_mode {
            app.cfg.save();
        }
    }
    if let Some(e) = &st.scan_error {
        ui.label(RichText::new(format!("{} {e}", tr("Suche fehlgeschlagen:"))).color(theme::RED));
    }
    if enabled && st.rows.is_empty() && st.scan_error.is_none() {
        ui.label(RichText::new(tr("Kein HID-Controller gefunden.")).color(theme::TEXT_DIM));
    }
    let mut manual_change: Option<(String, Option<String>)> = None;
    for r in &st.rows {
        ui.horizontal_wrapped(|ui| {
            let (txt, col) = match &r.status {
                Status::Running => (tr("● läuft").to_string(), theme::PLAY),
                Status::NoMapping => (tr("kein Mapping").to_string(), theme::TEXT_DIM),
                Status::Denied(_) => (tr("keine Berechtigung").to_string(), theme::RED),
                Status::Error(e) => (format!("{} {e}", tr("Fehler:")), theme::RED),
                Status::Stopped(w) => (format!("{} {w}", tr("getrennt:")), theme::CUE),
            };
            let name = if r.name.is_empty() {
                r.ids.clone()
            } else {
                r.name.clone()
            };
            ui.label(RichText::new(name).strong());
            ui.label(RichText::new(&r.ids).monospace().color(theme::TEXT_DIM));
            ui.label(RichText::new(txt).color(col));
            if let Some(m) = &r.mapping {
                ui.label(RichText::new(format!("– {m}")).color(theme::TEXT_DIM));
            }
            if r.status == Status::Running {
                ui.label(
                    RichText::new(format!("{} {}", r.reports, tr("Reports")))
                        .monospace()
                        .color(theme::TEXT_DIM),
                );
                let label = if r.recording {
                    tr("■ Aufnahme beenden")
                } else {
                    tr("● Reports aufnehmen")
                };
                if ui
                    .button(label)
                    .on_hover_text(tr(
                        "Speichert die Eingangs-Reports des Geräts in eine Datei, die du per \
                         Issue schicken kannst (docs/QA.md).",
                    ))
                    .clicked()
                {
                    hid.send(Cmd::Record(r.key.clone(), !r.recording));
                }
            }
            // A device without a mapping: choose one by hand.
            if matches!(r.status, Status::NoMapping) && !st.mappings.is_empty() {
                egui::ComboBox::from_id_salt(("hid_manual", &r.key))
                    .selected_text(tr("Mapping wählen …"))
                    .show_ui(ui, |ui| {
                        for (name, file, by_hand) in &st.mappings {
                            let label = if *by_hand {
                                format!("{name} ({})", tr("von Hand wählen"))
                            } else {
                                name.clone()
                            };
                            if ui.selectable_label(false, label).clicked() {
                                manual_change = Some((r.ids.clone(), Some(file.clone())));
                            }
                        }
                    });
            }
            if app.cfg.hid.manual.contains_key(&r.ids)
                && ui.small_button(tr("Auswahl zurücknehmen")).clicked()
            {
                manual_change = Some((r.ids.clone(), None));
            }
        });
        if let Status::Denied(a) = &r.status {
            match a {
                Access::LinuxRules => {
                    ui.label(
                        RichText::new(tr(
                            "Linux: Das System erlaubt keinen Zugriff auf das Gerät. Die Regeldatei \
                             packaging/linux/70-cratedeck-hid.rules (im AppImage unter \
                             usr/share/cratedeck/) einrichten, dann Gerät aus- und einstecken:",
                        ))
                        .color(theme::CUE),
                    );
                    let mut cmd = hid_ctl::hints::LINUX_COMMAND.to_string();
                    ui.add(
                        egui::TextEdit::singleline(&mut cmd)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY),
                    );
                }
                Access::MacInputMonitoring => {
                    ui.label(
                        RichText::new(tr(
                            "macOS: Das System fragt eventuell nach „Eingabeüberwachung“ \
                             (Systemeinstellungen → Datenschutz & Sicherheit). CrateDeck erlauben \
                             und das Gerät aus- und einstecken.",
                        ))
                        .color(theme::CUE),
                    );
                }
                Access::Other => {}
            }
        }
    }
    if let Some(p) = &st.last_recording {
        ui.label(
            RichText::new(format!("{} {}", tr("Aufnahme gespeichert:"), p.display()))
                .color(theme::TEXT_DIM),
        );
    }
    ui.horizontal(|ui| {
        if ui.button(tr("Neu suchen")).clicked() {
            hid.send(Cmd::Rescan);
        }
        ui.label(
            RichText::new(format!(
                "{} {}",
                st.mappings.len(),
                tr("HID-Mappings gefunden")
            ))
            .color(theme::TEXT_DIM),
        );
    });
    if let Some((ids, file)) = manual_change {
        match &file {
            Some(f) => {
                app.cfg.hid.manual.insert(ids.clone(), f.clone());
            }
            None => {
                app.cfg.hid.manual.remove(&ids);
            }
        }
        hid.send(Cmd::Manual(ids, file));
        if !app.demo_mode {
            app.cfg.save();
        }
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(500));
}
