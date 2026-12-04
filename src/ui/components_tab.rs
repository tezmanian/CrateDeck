//! Settings tab "Komponenten": every optional building block with its
//! status, source and the fallback that is active when it is missing.
//!
//! This is the user-facing side of CrateDeck's component model: features that
//! depend on something external (a driver SDK, a model download, a native
//! library) always have a built-in fallback, and this tab shows which one is
//! in use. Downloadable parts (AI models) can be installed from here.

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
            name: "ASIO-Treiber",
            purpose: "Niedrigste Latenz mit Pro-Audio-Interfaces",
            state: if has("ASIO") {
                State::Active("im Build enthalten".into())
            } else {
                State::Missing("nicht im Build (ASIO-SDK + LLVM nötig)".into())
            },
            source: "Steinberg ASIO SDK (eigener Download wegen Lizenz)",
            fallback: "WASAPI",
        });
    } else {
        v.push(Row {
            name: "JACK",
            purpose: "Professionelles Audio-Routing",
            state: if has("JACK") {
                State::Active("im Build enthalten".into())
            } else {
                State::Missing("nicht im Build (Feature „jack“)".into())
            },
            source: "libjack (Systempaket)",
            fallback: if cfg!(target_os = "macos") {
                "CoreAudio"
            } else {
                "ALSA"
            },
        });
    }
    v.push(Row {
        name: "Echtzeit-Priorität",
        purpose: "Audio-Thread vor anderen Programmen bevorzugen",
        state: if app.engine.shared.master.rt_priority.get() {
            State::Active("aktiv".into())
        } else if app.engine.output().is_some_and(|o| o.is_null()) {
            State::Missing("keine Audioausgabe aktiv".into())
        } else {
            State::Missing("vom System nicht gewährt".into())
        },
        source: "audio_thread_priority (eingebaut)",
        fallback: "normale Thread-Priorität",
    });
    v.push(Row {
        name: "Keylock hohe Qualität",
        purpose: "Tonhöhe bei Tempoänderung halten",
        state: if app.cfg.keylock_hq {
            State::Active("Signalsmith Stretch".into())
        } else {
            State::Off("ausgeschaltet".into())
        },
        source: "Signalsmith Stretch, MIT (eingebaut)",
        fallback: "einfacher Pitch-Shifter (gut bis ±8 %)",
    });
    v.push(Row {
        name: "ONNX Runtime",
        purpose: "KI-Berechnung (Stems)",
        state: State::Active("eingebaut".into()),
        source: "Microsoft ONNX Runtime über ort",
        fallback: "DSP-Stem-Trennung",
    });
    let model = app.stem_model();
    let installed = crate::ai_stems::MODELS
        .iter()
        .filter(|m| crate::ai_stems::is_installed(m))
        .count();
    v.push(Row {
        name: "KI-Stem-Modelle",
        purpose: "Saubere Vocals/Drums/Bass/Melodie",
        state: match model {
            Some(m) => State::Active(format!("{} aktiv ({installed} installiert)", m.name)),
            None if installed > 0 => State::Off(format!("{installed} installiert, DSP gewählt")),
            None => State::Missing("kein Modell heruntergeladen".into()),
        },
        source: "Hugging Face (Download unten)",
        fallback: "DSP-Stem-Trennung",
    });
    v.push(Row {
        name: "Timecode-Eingang",
        purpose: "Plattenspieler steuern die Decks",
        state: if app.engine.timecode_input().is_some() {
            State::Active("aktiv".into())
        } else {
            State::Off("nicht eingerichtet".into())
        },
        source: "eingebaut",
        fallback: "Bedienung per Maus/Tastatur/MIDI",
    });
    v.push(Row {
        name: "MIDI-Controller",
        purpose: "Hardware-Bedienung",
        state: match &app.midi.conn {
            Some(c) => State::Active(c.name.clone()),
            None => State::Off("kein Controller verbunden".into()),
        },
        source: "midir (eingebaut), Mappings als TOML",
        fallback: "Maus/Tastatur",
    });
    v
}

/// Draw the tab.
pub fn components_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(
            "Optionale Bausteine und was CrateDeck stattdessen nutzt, wenn einer fehlt. \
             Grün = aktiv, gelb = ausgeschaltet, grau = nicht vorhanden (Rückfall aktiv).",
        )
        .color(theme::TEXT_DIM),
    );
    ui.add_space(6.0);
    egui::Grid::new("components")
        .striped(true)
        .num_columns(4)
        .spacing([14.0, 6.0])
        .min_col_width(150.0)
        .max_col_width(320.0)
        .show(ui, |ui| {
            for h in ["Komponente", "Status", "Quelle", "Rückfall"] {
                ui.label(RichText::new(h).strong().color(theme::TEXT_DIM));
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
