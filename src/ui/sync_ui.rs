//! Settings → Sync (MIDI Clock out) and the CLK button in the top bar.

use eframe::egui::{self, RichText};

use super::{theme, widgets};
use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// Tempo of the master now (BPM) if a master plays.
fn master_bpm(app: &CrateDeckApp) -> Option<f64> {
    app.engine
        .shared
        .clock
        .read()
        .map(|(_, s)| s)
        .filter(|s| s.playing)
        .map(|s| s.bpm)
}

/// "CLK 124.0" in the top bar; a click switches the clock on or off.
pub fn top_bar(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    link_button(app, ui);
    if app.cfg.sync.clock_ports.is_empty() && !app.cfg.sync.clock_enabled {
        return;
    }
    let on = app.cfg.sync.clock_enabled;
    let label = match (on, master_bpm(app)) {
        (true, Some(b)) => format!("CLK {b:.1}"),
        _ => "CLK".to_string(),
    };
    if widgets::toggle(ui, &label, on, theme::PLAY, 74.0)
        .on_hover_text(tr(
            "MIDI Clock: Tempo und Takt des Sync-Masters an die gewählten MIDI-Ausgänge senden (Einstellungen → Sync)",
        ))
        .clicked()
    {
        app.cfg.sync.clock_enabled = !on;
        app.cfg.save();
    }
    ui.add_space(6.0);
}

/// "LINK · 2" in the top bar (only in builds with Ableton Link).
fn link_button(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    if !crate::link::available() {
        return;
    }
    let on = app.cfg.sync.link_enabled;
    #[cfg(has_link)]
    let label = match app.link_status() {
        Some(s) => format!("LINK · {}", s.peers),
        None => "LINK".to_string(),
    };
    #[cfg(not(has_link))]
    let label = "LINK".to_string();
    if widgets::toggle(ui, &label, on, theme::CUE, 78.0)
        .on_hover_text(tr(
            "Ableton Link: Tempo und Takt mit anderen Programmen im Netz teilen (Einstellungen → Sync)",
        ))
        .clicked()
    {
        app.cfg.sync.link_enabled = !on;
        app.cfg.save();
    }
    ui.add_space(6.0);
}

/// Text of the role for display.
#[cfg(has_link)]
fn role_text(r: Option<core_audio::clock::Role>) -> String {
    match r {
        Some(core_audio::clock::Role::Leading) => tr("CrateDeck gibt das Tempo vor").to_string(),
        Some(core_audio::clock::Role::Following) => tr("CrateDeck folgt Link").to_string(),
        None => String::new(),
    }
}

/// The Link part of the Sync tab.
fn link_section(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Ableton Link")).strong());
    if !crate::link::available() {
        ui.label(
            RichText::new(tr(
                "Ableton Link ist in diesem Build nicht enthalten (Quellen unter third_party/link fehlen: git submodule update --init --recursive).",
            ))
            .size(11.0)
            .color(theme::TEXT_DIM),
        );
        return;
    }
    let mut changed = false;
    changed |= ui
        .checkbox(&mut app.cfg.sync.link_enabled, tr("Link an"))
        .changed();
    ui.horizontal(|ui| {
        ui.label(tr("Quantum (Beats pro Takt):"));
        changed |= ui
            .add(egui::Slider::new(&mut app.cfg.sync.link_quantum, 1.0..=16.0).integer())
            .changed();
    });
    changed |= ui
        .checkbox(&mut app.cfg.sync.link_start_stop, tr("Start/Stop teilen"))
        .on_hover_text(tr(
            "Play auf dem Master-Deck startet die Sitzung; ein Start aus der Sitzung startet das erste geladene Deck auf dem nächsten Takt",
        ))
        .changed();
    changed |= ui
        .checkbox(&mut app.cfg.sync.link_as_master, tr("Link als Master"))
        .on_hover_text(tr(
            "Das Master-Deck folgt Tempo und Phase der Sitzung. Ohne Häkchen folgen nur Decks mit SYNC, wenn andere in der Sitzung sind; ein Deck ohne SYNC gibt das Tempo vor.",
        ))
        .changed();
    #[cfg(has_link)]
    if let Some(s) = app.link_status() {
        ui.label(tf!(
            "{} Teilnehmer · {:.1} BPM · {}",
            "{} peers · {:.1} BPM · {}",
            s.peers,
            s.tempo,
            role_text(s.role)
        ));
        if s.out_of_range {
            ui.label(
                RichText::new(tr(
                    "Der Pitch-Bereich des Decks reicht für dieses Tempo nicht – größeren Bereich wählen",
                ))
                .color(theme::CUE),
            );
        }
    }
    if changed {
        app.cfg.save();
    }
    ui.label(
        RichText::new(tr(
            "„Ableton Link“ ist eine Bezeichnung der Ableton AG. Die Link-Technik steht unter GPL-2.0-or-later (siehe THIRD_PARTY.md).",
        ))
        .size(10.5)
        .color(theme::TEXT_DIM),
    );
}

/// The Sync tab.
pub fn sync_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("MIDI Clock")).strong());
    ui.label(
        RichText::new(tr(
            "Sendet das Tempo des Sync-Masters (Master-Deck) mit 24 Impulsen pro Viertel an Drumcomputer und Synthesizer: Start auf dem nächsten Takt, Stopp beim Anhalten. In der Sandbox folgt die Clock dem echten Master.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    let mut changed = false;
    changed |= ui
        .checkbox(&mut app.cfg.sync.clock_enabled, tr("MIDI Clock senden"))
        .changed();
    ui.label(tr("Ausgänge:"));
    let outs = midi::list_outputs();
    if outs.is_empty() {
        ui.label(RichText::new(tr("Kein MIDI-Ausgang gefunden")).color(theme::TEXT_DIM));
    }
    for o in &outs {
        let mut on = app.cfg.sync.clock_ports.contains(o);
        if ui.checkbox(&mut on, o).changed() {
            if on {
                app.cfg.sync.clock_ports.push(o.clone());
            } else {
                app.cfg.sync.clock_ports.retain(|p| p != o);
            }
            changed = true;
        }
    }
    ui.horizontal(|ui| {
        ui.label(tr("Latenz-Ausgleich:"));
        changed |= ui
            .add(
                egui::Slider::new(&mut app.cfg.sync.clock_latency_ms, -50.0..=100.0)
                    .suffix(" ms")
                    .fixed_decimals(1),
            )
            .on_hover_text(tr(
                "Verschiebt die Clock gegenüber dem Gehörten; negativ: früher senden. Die Latenz des Audiogeräts ist schon eingerechnet.",
            ))
            .changed();
    });
    changed |= ui
        .checkbox(
            &mut app.cfg.sync.clock_song_position,
            tr("Song Position Pointer vor dem Start senden"),
        )
        .changed();
    if let Some((s, _)) = &app.clock {
        if let Ok(f) = s.failed.lock() {
            for p in f.iter() {
                ui.label(
                    RichText::new(tf!(
                        "Ausgang nicht zu öffnen: {p}",
                        "Output could not be opened: {p}"
                    ))
                    .color(theme::RED),
                );
            }
        }
    }
    match master_bpm(app) {
        Some(b) => ui.label(tf!(
            "Master spielt mit {b:.1} BPM",
            "Master plays at {b:.1} BPM"
        )),
        None => ui.label(RichText::new(tr("Kein Master spielt")).color(theme::TEXT_DIM)),
    };
    if changed {
        app.cfg.save();
    }
    ui.separator();
    link_section(app, ui);
}
