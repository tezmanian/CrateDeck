//! Settings tab "Komponenten": every optional building block with its
//! status, source and the fallback that is active when it is missing.
//!
//! This is the user-facing side of CrateDeck's component model: features that
//! depend on something external (a driver SDK, a model download, a native
//! library) always have a built-in fallback, and this tab shows which one is
//! in use. Downloadable parts (AI models) can be installed from here.

use crate::i18n::tr;
use eframe::egui::{self, RichText};

use super::theme;
use crate::app::CrateDeckApp;

/// State of one component.
enum State {
    /// Present and in use.
    Active(String),
    /// Present but switched off by the user.
    Off(String),
    /// Not available – the fallback is used.
    Missing(String),
}

struct Row {
    name: &'static str,
    purpose: &'static str,
    state: State,
    source: &'static str,
    fallback: &'static str,
}

fn rows(app: &CrateDeckApp) -> Vec<Row> {
    let hosts = core_audio::output::list_hosts();
    let has = |h: &str| hosts.iter().any(|x| x.eq_ignore_ascii_case(h));
    let mut v = Vec::new();
    if cfg!(target_os = "windows") {
        v.push(Row {
            name: tr("ASIO-Treiber"),
            purpose: tr("Niedrigste Latenz mit Pro-Audio-Interfaces"),
            state: if has("ASIO") {
                State::Active(tr("im Build enthalten").into())
            } else {
                State::Missing(tr("nicht im Build (ASIO-SDK + LLVM nötig)").into())
            },
            source: tr("Steinberg ASIO SDK (eigener Download wegen Lizenz)"),
            fallback: "WASAPI",
        });
    } else {
        v.push(Row {
            name: "JACK",
            purpose: tr("Professionelles Audio-Routing"),
            state: if has("JACK") {
                State::Active(tr("im Build enthalten").into())
            } else {
                State::Missing(tr("nicht im Build (Feature „jack“)").into())
            },
            source: tr("libjack (Systempaket)"),
            fallback: if cfg!(target_os = "macos") {
                "CoreAudio"
            } else {
                "ALSA"
            },
        });
    }
    v.push(Row {
        name: tr("Echtzeit-Priorität"),
        purpose: tr("Audio-Thread vor anderen Programmen bevorzugen"),
        state: if app.engine.shared.master.rt_priority.get() {
            State::Active("aktiv".into())
        } else if app.engine.output().is_some_and(|o| o.is_null()) {
            State::Missing(tr("keine Audioausgabe aktiv").into())
        } else {
            State::Missing(tr("vom System nicht gewährt").into())
        },
        source: tr("audio_thread_priority (eingebaut)"),
        fallback: tr("normale Thread-Priorität"),
    });
    v.push(Row {
        name: tr("Keylock hohe Qualität"),
        purpose: tr("Tonhöhe bei Tempoänderung halten"),
        state: if app.cfg.keylock_hq {
            State::Active("Signalsmith Stretch".into())
        } else {
            State::Off("ausgeschaltet".into())
        },
        source: tr("Signalsmith Stretch, MIT (eingebaut)"),
        fallback: tr("einfacher Pitch-Shifter (gut bis ±8 %)"),
    });
    v.push(Row {
        name: "ONNX Runtime",
        purpose: tr("KI-Berechnung (Stems)"),
        state: State::Active(tr("eingebaut").into()),
        source: tr("Microsoft ONNX Runtime über ort"),
        fallback: tr("DSP-Stem-Trennung"),
    });
    let model = app.stem_model();
    let installed = crate::ai_stems::MODELS
        .iter()
        .filter(|m| crate::ai_stems::is_installed(m))
        .count();
    v.push(Row {
        name: tr("KI-Stem-Modelle"),
        purpose: tr("Saubere Vocals/Drums/Bass/Melodie"),
        state: match model {
            Some(m) => State::Active(tf!(
                "{} aktiv ({installed} installiert)",
                "{} active ({installed} installed)",
                m.name
            )),
            None if installed > 0 => State::Off(tf!(
                "{installed} installiert, DSP gewählt",
                "{installed} installed, DSP selected"
            )),
            None => State::Missing(tr("kein Modell heruntergeladen").into()),
        },
        source: tr("Hugging Face (Download unten)"),
        fallback: tr("DSP-Stem-Trennung"),
    });
    v.push(Row {
        name: tr("Timecode-Eingang"),
        purpose: tr("Plattenspieler steuern die Decks"),
        state: if app.engine.timecode_input().is_some() {
            State::Active("aktiv".into())
        } else {
            State::Off(tr("nicht eingerichtet").into())
        },
        source: tr("eingebaut"),
        fallback: tr("Bedienung per Maus/Tastatur/MIDI"),
    });
    v.push(Row {
        name: tr("MIDI-Controller"),
        purpose: tr("Hardware-Bedienung"),
        state: match &app.midi.conn {
            Some(c) => State::Active(c.name.clone()),
            None => State::Off(tr("kein Controller verbunden").into()),
        },
        source: tr("midir (eingebaut), Mappings als TOML"),
        fallback: tr("Maus/Tastatur"),
    });
    v
}

/// Draw the tab.
pub fn components_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tr(
            "Optionale Bausteine und was CrateDeck stattdessen nutzt, wenn einer fehlt. \
             Grün = aktiv, gelb = ausgeschaltet, grau = nicht vorhanden (Rückfall aktiv).",
        ))
        .color(theme::TEXT_DIM),
    );
    ui.add_space(6.0);
    let col = ((ui.available_width() - 3.0 * 14.0 - 32.0) / 4.0).clamp(80.0, 320.0);
    egui::Grid::new("components")
        .striped(true)
        .num_columns(4)
        .spacing([14.0, 6.0])
        .min_col_width(col)
        .max_col_width(col)
        .show(ui, |ui| {
            for h in ["Komponente", "Status", "Quelle", "Rückfall"] {
                ui.label(RichText::new(tr(h)).strong().color(theme::TEXT_DIM));
            }
            ui.end_row();
            for r in rows(app) {
                ui.vertical(|ui| {
                    ui.label(RichText::new(r.name).strong());
                    ui.label(RichText::new(r.purpose).size(11.0).color(theme::TEXT_DIM));
                });
                let (txt, col) = match &r.state {
                    State::Active(s) => (s.clone(), theme::PLAY),
                    State::Off(s) => (s.clone(), theme::CUE),
                    State::Missing(s) => (s.clone(), theme::TEXT_DIM),
                };
                ui.horizontal(|ui| {
                    // Painted status dot (not every font has ●).
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.5, col);
                    ui.add(egui::Label::new(RichText::new(txt).color(col)).wrap());
                });
                ui.label(RichText::new(r.source).size(11.5));
                ui.label(RichText::new(r.fallback).size(11.5));
                ui.end_row();
            }
        });
    ui.separator();
    super::models_tab::ai_model_settings(app, ui);
}
