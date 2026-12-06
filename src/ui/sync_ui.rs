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
    ui.label(RichText::new(tr("Ableton Link")).strong());
    ui.label(
        RichText::new(tr(
            "Ableton Link ist in dieser Version noch nicht eingebaut (die Bibliothek braucht CMake und einen C++-Compiler beim Bauen, siehe docs/sync.md). Die Rechenlogik für Tempo, Takt und Rollen ist vorbereitet und getestet.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
}
