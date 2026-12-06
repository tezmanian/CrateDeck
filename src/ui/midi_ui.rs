//! Settings → MIDI: detected controller and active mapping, guided learning
//! with the real device, the MIDI monitor and the audio setup a controller
//! with a built-in sound card suggests.

use crossbeam_channel::Receiver;
use eframe::egui::{self, RichText};
use midi::compiled::{Outcome, Router};
use midi::guide::Guide;
use midi::{Mapping, MidiEvent};

use super::theme;
use crate::app::CrateDeckApp;
use crate::controller::{bundled, user_dir, user_mappings, Origin};
use crate::i18n::{is_en, tr};

/// A running guided learning.
pub struct GuideUi {
    guide: Guide,
    base: Mapping,
    rx: Receiver<MidiEvent>,
    /// The current step is recognised.
    ready: bool,
    /// File name for the result.
    file: String,
}

/// Controller block at the top of the MIDI tab.
pub fn controller_section(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let mapping = app
        .midi
        .mapping
        .lock()
        .map(|m| m.clone())
        .unwrap_or_default();
    let connected = app.midi.conn.as_ref().map(|c| c.name.clone());
    egui::Grid::new("ctl_info")
        .num_columns(2)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            ui.label(tr("Erkanntes Gerät:"));
            ui.label(
                RichText::new(connected.clone().unwrap_or_else(|| tr("keins").into())).strong(),
            );
            ui.end_row();
            ui.label(tr("Aktives Mapping:"));
            let origin = match &app.midi.origin {
                Origin::Learn => tr("MIDI-Learn").to_string(),
                Origin::User(p) => tf!("eigene Datei {}", "own file {}", p.display()),
                Origin::Bundled(f) => tf!("mitgeliefert ({f})", "bundled ({f})"),
            };
            ui.label(format!("{} – {origin}", mapping.name));
            ui.end_row();
            if !mapping.author.is_empty() || !mapping.version.is_empty() {
                ui.label(tr("Autor / Version:"));
                ui.label(format!("{} / {}", mapping.author, mapping.version));
                ui.end_row();
            }
            if !mapping.source.is_empty() {
                ui.label(tr("Herkunft:"));
                ui.label(
                    RichText::new(&mapping.source)
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
                ui.end_row();
            }
            ui.label(tr("Zuordnungen / LEDs:"));
            ui.label(format!(
                "{} / {}",
                mapping.bindings.len(),
                mapping.outputs.len()
            ));
            ui.end_row();
        });
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("other_mapping")
            .selected_text(tr("Anderes Mapping wählen …"))
            .width(220.0)
            .show_ui(ui, |ui| {
                for (p, m) in user_mappings(&user_dir()) {
                    if ui.button(format!("{} ({})", m.name, tr("eigene"))).clicked() {
                        app.set_mapping(m, Origin::User(p));
                    }
                }
                for (f, m) in bundled() {
                    let tag = if m.version == "Mixxx" {
                        tr("Community (Mixxx), ungetestet")
                    } else {
                        tr("mitgeliefert")
                    };
                    if ui.button(format!("{} ({})", m.name, tag)).clicked() {
                        app.set_mapping(m, Origin::Bundled(f));
                    }
                }
                if ui.button(tr("MIDI-Learn-Mapping")).clicked() {
                    let m = Mapping::load(&crate::controller::learn_path())
                        .unwrap_or_else(|_| Mapping::generic_two_deck());
                    app.set_mapping(m, Origin::Learn);
                }
            });
        if matches!(app.midi.origin, Origin::Bundled(_))
            && ui
                .button(tr("Als eigene Kopie bearbeiten"))
                .on_hover_text(tr("Speichert das Mapping im eigenen Ordner; die Kopie hat dann Vorrang"))
                .clicked()
        {
            app.copy_mapping_to_user();
        }
        if ui
            .button(tr("Eingang erneut verbinden"))
            .on_hover_text(tr("Controller neu öffnen (z. B. nach dem Wiedereinstecken)"))
            .clicked()
        {
            if let Some(n) = connected.clone().or_else(|| app.cfg.midi_device.clone()) {
                app.midi.failed = None;
                app.connect_midi(&n, ctx);
            }
        }
        if !mapping.guide.is_empty()
            && connected.is_some()
            && ui
                .button(tr("Geführt anlernen …"))
                .on_hover_text(tr(
                    "Fragt jedes Bedienelement des Geräts nacheinander ab und übernimmt die echten MIDI-Nummern",
                ))
                .clicked()
        {
            start_guide(app, &mapping);
        }
        if ui.selectable_label(app.midi.monitor_open, tr("Monitor")).clicked() {
            app.midi.monitor_open = !app.midi.monitor_open;
        }
    });
    super::mixxx_ui::buttons(app, ui);
    if !mapping.guide.is_empty() && mapping.bindings.is_empty() {
        ui.label(
            RichText::new(tr(
                "Dieses Mapping enthält noch keine geprüften Zuordnungen – „Geführt anlernen“ richtet das Gerät einmalig ein.",
            ))
            .color(theme::CUE),
        );
    }
    if !mapping.verified
        && !mapping.bindings.is_empty()
        && !matches!(app.midi.origin, Origin::Learn)
    {
        ui.label(
            RichText::new(tr(
                "Dieses Mapping ist noch nicht am Gerät geprüft – Rückmeldung erwünscht (GitHub-Issue „Controller mapping“)",
            ))
            .color(theme::CUE),
        );
    }
    if let Some(h) = &app.midi.script {
        let st = h.status();
        let (text, col) = match (&st.error, st.running) {
            (Some(e), _) => (
                tf!(
                    "Mixxx-Skript angehalten: {e} (die nativen Zuordnungen laufen weiter)",
                    "Mixxx script stopped: {e} (the native controls keep working)"
                ),
                theme::CUE,
            ),
            (None, true) => (tr("Mixxx-Skript läuft").to_string(), theme::TEXT_DIM),
            (None, false) => (tr("Mixxx-Skript startet …").to_string(), theme::TEXT_DIM),
        };
        ui.label(RichText::new(text).size(11.0).color(col));
    }
    if mapping.follow_device_pad_mode {
        ui.label(
            RichText::new(tr(
                "Die Pad-Modi stellt das Gerät ein; die Anzeige der Pads folgt dem Modus der zuletzt gedrückten Pads.",
            ))
            .size(11.0)
            .color(theme::TEXT_DIM),
        );
    }
    let has_base_light = mapping.outputs.iter().any(|o| o.base_light)
        || mapping.on_connect.iter().any(|m| !m.light.is_empty());
    if has_base_light {
        ui.horizontal(|ui| {
            ui.label(tr("Beleuchtung am Gerät:"));
            let name = |l: midi::raw::BaseLight| match l {
                midi::raw::BaseLight::Device => tr("Gerät (eigene Lichtshow)"),
                midi::raw::BaseLight::Level => tr("Pegel des Decks"),
                midi::raw::BaseLight::Off => tr("aus"),
            };
            egui::ComboBox::from_id_salt("base_light")
                .selected_text(name(app.cfg.midi_base_light))
                .show_ui(ui, |ui| {
                    for l in midi::raw::BaseLight::ALL {
                        if ui
                            .selectable_value(&mut app.cfg.midi_base_light, l, name(l))
                            .clicked()
                        {
                            app.cfg.save();
                        }
                    }
                });
        });
    }
}

fn start_guide(app: &mut CrateDeckApp, base: &Mapping) {
    let (tx, rx) = crossbeam_channel::unbounded();
    if let Ok(mut g) = app.midi.guide_events.lock() {
        *g = Some(tx);
    }
    let file = match &app.midi.origin {
        Origin::Bundled(f) => f.clone(),
        Origin::User(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "controller.toml".into()),
        Origin::Learn => "controller.toml".into(),
    };
    app.midi.guide = Some(GuideUi {
        guide: Guide::new(base.guide.clone()),
        base: base.clone(),
        rx,
        ready: false,
        file,
    });
}

fn stop_guide(app: &mut CrateDeckApp) {
    if let Ok(mut g) = app.midi.guide_events.lock() {
        *g = None;
    }
    app.midi.guide = None;
}

/// Windows of the MIDI tab (shown from any screen).
pub fn windows(app: &mut CrateDeckApp, ctx: &egui::Context) {
    guide_window(app, ctx);
    monitor_window(app, ctx);
    audio_offer(app, ctx);
}

fn guide_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(mut g) = app.midi.guide.take() else {
        return;
    };
    while let Ok(ev) = g.rx.try_recv() {
        if g.guide.feed(&ev) {
            g.ready = true;
        }
    }
    let mut open = true;
    let mut finish = false;
    let mut cancel = false;
    let total = g.guide.steps.len();
    egui::Window::new(tr("Controller geführt anlernen"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(tr(
                    "Jedes Bedienelement nacheinander betätigen – CrateDeck übernimmt die Nummern direkt vom Gerät.",
                ))
                .size(11.5)
                .color(theme::TEXT_DIM),
            );
            ui.add(egui::ProgressBar::new(g.guide.index as f32 / total.max(1) as f32).text(format!(
                "{} / {total}",
                g.guide.index.min(total)
            )));
            let Some(step) = g.guide.step().cloned() else {
                ui.label(RichText::new(tr("Fertig.")).strong());
                ui.horizontal(|ui| {
                    if ui.button(tr("Speichern und verwenden")).clicked() {
                        finish = true;
                    }
                    if ui.button(tr("Zurück")).clicked() {
                        g.guide.back();
                        g.ready = false;
                    }
                });
                return;
            };
            let label = if is_en() { &step.label_en } else { &step.label };
            ui.add_space(6.0);
            ui.label(RichText::new(label).size(18.0).strong().color(theme::CUE));
            if step.layer == midi::Layer::Shift {
                ui.label(tr("(dabei SHIFT gedrückt halten)"));
            }
            let found = g.guide.found;
            ui.label(match found.key {
                Some(k) => {
                    let mut s = k.to_string();
                    if let Some(l) = found.lsb {
                        s.push_str(&tf!(" + CC {l} (14 Bit)", " + CC {l} (14 bit)"));
                    }
                    if let Some(e) = found.encoding {
                        s.push_str(&format!(" · {e:?}"));
                    }
                    tf!("Erkannt: {s}", "Detected: {s}")
                }
                None => tr("Warte auf das Bedienelement …").to_string(),
            });
            // LED check on this button's note.
            let led_test = g.ready && step.led.is_some();
            if led_test {
                if let (Some(k), Some(out)) = (found.key, app.midi.out.as_mut()) {
                    let key = k;
                    let o = midi::OutputBinding::new("test", key, 127, 0);
                    out.send(&o.message(midi::leds::blink_on(
                        app.midi.started.elapsed().as_millis() as u64,
                    )));
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                ui.label(tr("Blinkt die Lampe dieser Taste?"));
            }
            ui.horizontal(|ui| {
                if led_test {
                    if ui.button(tr("Ja, sie blinkt")).clicked() {
                        led_off(app, &g);
                        g.guide.accept(true);
                        g.ready = false;
                    }
                    if ui.button(tr("Nein")).clicked() {
                        led_off(app, &g);
                        g.guide.accept(false);
                        g.ready = false;
                    }
                } else if ui
                    .add_enabled(found.key.is_some(), egui::Button::new(tr("Weiter")))
                    .clicked()
                {
                    g.guide.accept(false);
                    g.ready = false;
                }
                if ui
                    .button(if step.optional {
                        tr("Gibt es nicht – überspringen")
                    } else {
                        tr("Überspringen")
                    })
                    .clicked()
                {
                    g.guide.skip();
                    g.ready = false;
                }
                if ui.button(tr("Zurück")).clicked() {
                    g.guide.back();
                    g.ready = false;
                }
                if ui.button(tr("Abbrechen")).clicked() {
                    cancel = true;
                }
            });
        });
    if finish {
        let date = library::backup::date_of(library::now_secs());
        let source = format!(
            "Guided learning with the device on {date} (CrateDeck {}); {}",
            env!("CARGO_PKG_VERSION"),
            g.base.source
        );
        let mut m = g.guide.mapping(&g.base, &source);
        m.version = format!("{date} (guided)");
        let path = user_dir().join(&g.file);
        match m.save(&path) {
            Ok(()) => {
                let n = m.bindings.len();
                app.set_mapping(m, Origin::User(path.clone()));
                app.set_status(
                    tf!(
                        "{n} Bedienelemente angelernt – gespeichert in {}",
                        "{n} controls learned – saved to {}",
                        path.display()
                    ),
                    false,
                );
            }
            Err(e) => app.set_status(format!("MIDI-Mapping: {e}"), true),
        }
        stop_guide(app);
        return;
    }
    if !open || cancel {
        stop_guide(app);
        return;
    }
    app.midi.guide = Some(g);
}

fn led_off(app: &mut CrateDeckApp, g: &GuideUi) {
    if let (Some(k), Some(out)) = (g.guide.found.key, app.midi.out.as_mut()) {
        let key = k;
        out.send(&midi::OutputBinding::new("test", key, 127, 0).message(false));
    }
}

fn monitor_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    if !app.midi.monitor_open {
        return;
    }
    let mapping = app
        .midi
        .mapping
        .lock()
        .map(|m| m.clone())
        .unwrap_or_default();
    // Target names in the order the MIDI thread numbers them.
    let router: Router<String> = Router::new(mapping, |s| Some(s.to_string()));
    let label = |o: &Outcome| -> String {
        match o {
            Outcome::Unbound => tr("nicht belegt").to_string(),
            Outcome::Ignored => tr("ignoriert (regelt das Gerät)").to_string(),
            Outcome::Pending => tr("14 Bit: wartet auf zweite Hälfte").to_string(),
            Outcome::Shift => "shift".into(),
            Outcome::Bound(i) => router
                .entries
                .get(*i)
                .map(|e| e.target.clone())
                .unwrap_or_default(),
        }
    };
    let mut open = true;
    egui::Window::new(tr("MIDI-Monitor"))
        .open(&mut open)
        .default_size([620.0, 420.0])
        .show(ctx, |ui| {
            let Ok(mut mon) = app.midi.monitor.lock() else {
                return;
            };
            ui.horizontal(|ui| {
                let label_pause = if mon.paused { tr("Fortsetzen") } else { tr("Pause") };
                if ui.button(label_pause).clicked() {
                    mon.paused = !mon.paused;
                }
                if ui.button(tr("Leeren")).clicked() {
                    mon.clear();
                }
                if ui.button(tr("Als Text kopieren")).clicked() {
                    let text = mon.recording(|e| label(&e.outcome));
                    ui.ctx().copy_text(text);
                }
                if ui.button(tr("Aufnahme speichern …")).clicked() {
                    let text = mon.recording(|e| label(&e.outcome));
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("MIDI recording", &["txt"])
                        .set_file_name("midi-recording.txt")
                        .save_file()
                    {
                        let _ = std::fs::write(p, text);
                    }
                }
            });
            ui.label(
                RichText::new(tr(
                    "Letzte 200 Nachrichten: Zeit, Typ, Kanal, Nummer, Wert und was sie ausgelöst haben.",
                ))
                .size(11.0)
                .color(theme::TEXT_DIM),
            );
            egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                egui::Grid::new("mon_grid").striped(true).num_columns(6).show(ui, |ui| {
                    for h in [tr("Zeit"), tr("Typ"), tr("Kanal"), tr("Nummer"), tr("Wert"), tr("Ziel")] {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();
                    for e in mon.entries() {
                        let (kind, ch, num, val) = e.fields();
                        ui.label(
                            RichText::new(format!("{:.3}", e.t_ms as f64 / 1000.0)).monospace(),
                        );
                        ui.label(kind);
                        ui.label(ch.to_string());
                        ui.label(num.to_string());
                        ui.label(val.to_string());
                        let l = label(&e.outcome);
                        let c = match e.outcome {
                            Outcome::Unbound => theme::TEXT_DIM,
                            Outcome::Ignored => theme::TEXT_DIM,
                            _ => theme::CUE,
                        };
                        ui.label(RichText::new(l).color(c));
                        ui.end_row();
                    }
                });
            });
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    if !open {
        app.midi.monitor_open = false;
    }
}

fn audio_offer(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(hint) = app.midi.audio_offer.clone() else {
        return;
    };
    let mut decided = false;
    egui::Window::new(tr("Eingebaute Soundkarte verwenden?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(tf!(
                "Der Controller hat eine eigene Soundkarte „{}“. Soll CrateDeck sie verwenden – Master auf Kanälen {}/{}, Kopfhörer auf {}/{}?",
                "The controller has its own sound card “{}”. Should CrateDeck use it – master on channels {}/{}, headphones on {}/{}?",
                hint.device,
                hint.master[0],
                hint.master[1],
                hint.headphones[0],
                hint.headphones[1]
            ));
            if !hint.verified {
                ui.label(
                    RichText::new(tr(
                        "Die Kanalbelegung ist noch nicht mit dem Gerät geprüft: Kommt der Master nicht aus den Lautsprechern, in Einstellungen → Audio tauschen.",
                    ))
                    .size(11.0)
                    .color(theme::CUE),
                );
            }
            ui.horizontal(|ui| {
                if ui.button(tr("Ja, einstellen")).clicked() {
                    app.apply_audio_hint(&hint, ctx);
                    decided = true;
                }
                if ui.button(tr("Nein")).clicked() {
                    app.cfg.audio_offer_declined.push(hint.device.clone());
                    decided = true;
                }
                if ui.button(tr("Später")).clicked() {
                    decided = true;
                }
            });
        });
    if decided {
        app.midi.audio_offer = None;
    }
}
