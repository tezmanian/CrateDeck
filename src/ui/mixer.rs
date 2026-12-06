//! Mixer (gain, 3-band EQ with kills, filter, PFL, faders, meters, master,
//! headphones, crossfader) and the effect units.

use crate::i18n::tr;
use eframe::egui::{self, vec2, Align, Align2, FontId, Layout, RichText, Sense, Stroke};

use core_audio::color_fx::ChannelFx;
use core_audio::dsp::EqModel;
use core_audio::dsp::{eq_gain_to_knob, eq_knob_to_gain, trim_gain_to_knob, trim_knob_to_gain};
use core_audio::fx::FxKind;
use core_audio::{NUM_DECKS, NUM_FX_UNITS};

use super::theme;
use super::widgets::{self, ButtonStyle};
use crate::app::CrateDeckApp;
use crate::shortcuts::deck_letter;

const KNOB: f32 = 34.0;

/// Width of the mixer in the middle: at least 320 px and 24 % of the window
/// (with four decks more: four strips need room), never more than 40 %.
pub fn mixer_width(total_w: f32, four: bool) -> f32 {
    let (share, min) = if four { (0.32, 440.0) } else { (0.24, 320.0) };
    (total_w * share).max(min).min(total_w * 0.4)
}

/// Estimated width of a text in the UI font (Inter averages about 0.58 em per
/// character, capitals a bit more), plus the padding of a button.
pub fn text_width(text: &str, font_px: f32) -> f32 {
    text.chars().count() as f32 * font_px * 0.62 + 16.0
}

/// How the channel effects are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxLayout {
    /// Buttons with the full name, `cols` per row.
    Buttons {
        /// Buttons per row.
        cols: usize,
    },
    /// One selector ("FX: Dub Echo ▾").
    Selector,
}

/// Buttons in 3 columns if every full name fits, else 2, else a selector –
/// never a button narrower than its text.
pub fn fx_layout(avail_w: f32, labels: &[&str], font_px: f32, gap: f32) -> FxLayout {
    let need = labels
        .iter()
        .map(|l| text_width(l, font_px))
        .fold(0.0f32, f32::max);
    for cols in [3usize, 2] {
        let w = (avail_w - gap * (cols as f32 - 1.0)) / cols as f32;
        if w >= need {
            return FxLayout::Buttons { cols };
        }
    }
    FxLayout::Selector
}

/// Beat divisions offered for time based effects.
const FX_BEATS: [f32; 9] = [1.0 / 16.0, 0.125, 0.25, 0.5, 0.75, 1.0, 2.0, 4.0, 8.0];

/// Draw the mixer section.
pub fn mixer_panel(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let sh = app.engine.shared.clone();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER))
        .corner_radius(6)
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            let full_h = ui.available_height();
            let w = ui.available_width();
            let xfader_h = 36.0;
            // Two decks: A | master | B. Four decks: C A | master | B D
            // (the usual order on four-channel DJ mixers).
            let four = app.cfg.decks() == 4;
            let (left, right): (&[usize], &[usize]) = if four {
                (&[2, 0], &[1, 3])
            } else {
                (&[0], &[1])
            };
            let n = (left.len() + right.len()) as f32;
            let master_w = 100.0;
            let strip_w = (w - master_w - 12.0 - (n - 2.0) * 4.0) / n;
            // Effect buttons (one or two rows of three, or a selector) and
            // the microphone area get their own rows.
            let labels: Vec<&str> = ChannelFx::ALL.iter().map(|k| k.name()).collect();
            let fx_rows = match fx_layout(w - 12.0, &labels, 12.0, 4.0) {
                FxLayout::Buttons { cols } => labels.len().div_ceil(cols),
                FxLayout::Selector => 1,
            };
            let fx_bar_h = fx_rows as f32 * 22.0 + 2.0;
            let mic_h = 26.0;
            let body_h = (full_h - xfader_h - fx_bar_h - mic_h - 12.0).max(180.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &d in left {
                    channel_strip(app, ui, d, strip_w, body_h, four);
                }
                ui.allocate_ui_with_layout(
                    vec2(master_w, body_h),
                    Layout::top_down(Align::Center),
                    |ui| {
                        master_section(app, ui, body_h);
                    },
                );
                for &d in right {
                    channel_strip(app, ui, d, strip_w, body_h, four);
                }
            });
            channel_fx_bar(app, ui, &labels);
            super::live_ui::mic_area(app, ui);
            // Crossfader.
            ui.vertical_centered(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if four { "A C" } else { "A" })
                            .size(15.0)
                            .strong()
                            .color(theme::DECK_A),
                    );
                    let mut x = sh.mixer.crossfader.get();
                    let fw = ui.available_width() - 40.0;
                    if widgets::hfader(ui, &mut x, vec2(fw, 34.0), theme::TEXT)
                        .on_hover_text(tr("Crossfader (Doppelklick = Mitte)"))
                        .changed()
                    {
                        sh.mixer.crossfader.set(x);
                    }
                    ui.label(
                        RichText::new(if four { "B D" } else { "B" })
                            .size(15.0)
                            .strong()
                            .color(theme::DECK_B),
                    );
                });
            });
        });
}

fn channel_strip(
    app: &mut CrateDeckApp,
    ui: &mut egui::Ui,
    d: usize,
    w: f32,
    h: f32,
    show_xfader: bool,
) {
    let sh = app.engine.shared.clone();
    let p = &sh.decks[d];
    // Four channels: slightly smaller knobs so the strip fits the same height.
    let knob_d = if show_xfader { KNOB - 4.0 } else { KNOB - 2.0 };
    let color = theme::deck_color(d);
    ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(
            RichText::new(format!("CH {}", deck_letter(d)))
                .size(12.0)
                .strong()
                .color(color),
        );
        // Gain.
        let mut g = trim_gain_to_knob(p.gain.get());
        if widgets::knob(ui, &mut g, 0.5, "GAIN", true, theme::TEXT, knob_d)
            .on_hover_text(match app.decks[d].auto_gain {
                Some((db, lufs)) => tf!(
                    "Gain {:+.1} dB – Auto-Gain {db:+.1} dB (Track {lufs:.1} LUFS → Ziel {:.0} LUFS)", "Gain {:+.1} dB – auto-gain {db:+.1} dB (track {lufs:.1} LUFS → target {:.0} LUFS)",
                    (g - 0.5) * 24.0,
                    app.cfg.auto_gain_target
                ),
                None => format!("Gain {:+.1} dB", (g - 0.5) * 24.0),
            })
            .changed()
        {
            p.gain.set(trim_knob_to_gain(g));
        }
        // EQ with kills.
        for (band, label) in [(2usize, "HI"), (1, "MID"), (0, "LOW")] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let kill = p.kill[band].get();
                let kr = widgets::dj_button(
                    ui,
                    "KILL",
                    vec2(34.0, 20.0),
                    ButtonStyle {
                        color: theme::RED,
                        active: kill,
                        text_size: 10.0,
                    },
                )
                .on_hover_text(format!("{label} kill"));
                if kr.clicked() {
                    p.kill[band].toggle();
                }
                let mut v = eq_gain_to_knob(p.eq[band].get());
                let model = EqModel::from_u32(sh.mixer.eq_model.get());
                // Two bands: the mid knob does nothing (dimmed).
                let idle = model == EqModel::TwoBand && band == 1;
                let resp = widgets::knob(
                    ui,
                    &mut v,
                    0.5,
                    label,
                    true,
                    if kill {
                        theme::RED
                    } else if idle {
                        theme::TEXT_DIM
                    } else {
                        color
                    },
                    knob_d,
                )
                .on_hover_text(eq_hint(model, band, v));
                if resp.changed() {
                    p.eq[band].set(eq_knob_to_gain(v));
                }
            });
        }
        // Filter or the channel effect chosen in the mixer.
        let cfx = ChannelFx::from_u32(sh.mixer.channel_fx.get());
        let (l_txt, c_txt, r_txt) = cfx.knob_labels();
        let mut f = (p.filter.get() + 1.0) * 0.5;
        let txt = if (f - 0.5).abs() < 0.02 {
            c_txt
        } else if f < 0.5 {
            l_txt
        } else {
            r_txt
        };
        let color = if cfx == ChannelFx::Filter {
            theme::CUE
        } else {
            theme::LOOP
        };
        // PFL in the column of the kill buttons, next to the channel knob
        // (keeps the strip short enough for the effect bar).
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let pfl = p.pfl.get();
            if widgets::dj_button(
                ui,
                "CUE",
                vec2(34.0, 20.0),
                ButtonStyle {
                    color: theme::deck_color(d),
                    active: pfl,
                    text_size: 10.0,
                },
            )
            .on_hover_text(tr("Vorhören (PFL)"))
            .clicked()
            {
                p.pfl.toggle();
            }
            if widgets::knob(ui, &mut f, 0.5, txt, true, color, knob_d)
                .on_hover_text(channel_fx_hint(cfx))
                .changed()
            {
                p.filter.set(f * 2.0 - 1.0);
            }
        });
        if show_xfader {
            xfader_assign(ui, p, d);
        }
        ui.add_space(3.0);
        // Fader + meter.
        let rest = (ui.available_height() - 4.0).max(30.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let (mr, _) = ui.allocate_exact_size(vec2(14.0, rest), Sense::hover());
            widgets::meter(ui, mr, &app.decks[d].meter);
            let mut v = p.fader.get();
            if widgets::vfader(ui, &mut v, 1.0, vec2(34.0, rest), color, false).changed() {
                p.fader.set(v);
            }
        });
    });
}

/// Tooltip of an EQ knob: its gain in the current model.
fn eq_hint(model: EqModel, band: usize, knob: f32) -> String {
    let db = match model {
        EqModel::Isolator => {
            let g = eq_knob_to_gain(knob);
            if g <= 0.0 {
                return tr("Band ganz aus (Isolator)").to_string();
            }
            core_audio::dsp::gain_to_db(g)
        }
        EqModel::TwoBand if band == 1 => {
            return tr("2-Band-EQ: Mitten-Regler ohne Wirkung (Kill-Taste wirkt)").to_string()
        }
        _ => core_audio::dsp::shelf_knob_to_db(knob),
    };
    format!("{db:+.1} dB")
}

/// What the channel knob does with an effect.
fn channel_fx_hint(k: ChannelFx) -> &'static str {
    match k {
        ChannelFx::Filter => tr("Links: Low-Pass, rechts: High-Pass, Mitte: aus"),
        ChannelFx::DubEcho => {
            tr("Dub Echo im Takt: links ¼ Beat, rechts ¾ Beat – klingt nach dem Zurückdrehen aus")
        }
        ChannelFx::Space => {
            tr("Hall: links dunkel, rechts hell – klingt nach dem Zurückdrehen aus")
        }
        ChannelFx::Noise => tr("Rauschen mit Filter-Sweep: links Tiefpass, rechts Hochpass"),
        ChannelFx::GateCrush => tr("Links: Gate im Takt (16tel), rechts: Bitcrusher"),
        ChannelFx::Pitch => tr("Pitch-Wobble: links langsam und tief, rechts schnelles Vibrato"),
    }
}

/// Effect choice for all channel knobs (like the colour effect buttons of
/// a club mixer): buttons with the full name in rows of three or two, or –
/// when the mixer is too narrow for the text – one selector.
fn channel_fx_bar(app: &mut CrateDeckApp, ui: &mut egui::Ui, labels: &[&str]) {
    let cur = ChannelFx::from_u32(app.engine.shared.mixer.channel_fx.get());
    let w = ui.available_width();
    let gap = 4.0;
    let hover = |k: ChannelFx| {
        format!(
            "{}\n{}",
            tr("Kanal-FX für alle Kanalregler"),
            channel_fx_hint(k)
        )
    };
    match fx_layout(w, labels, 12.0, gap) {
        FxLayout::Buttons { cols } => {
            let bw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
            ui.spacing_mut().item_spacing = vec2(gap, 3.0);
            for row in ChannelFx::ALL.chunks(cols) {
                ui.horizontal(|ui| {
                    for &k in row {
                        let on = k == cur;
                        if widgets::dj_button(
                            ui,
                            k.name(),
                            vec2(bw, 20.0),
                            ButtonStyle {
                                color: if k == ChannelFx::Filter {
                                    theme::CUE
                                } else {
                                    theme::LOOP
                                },
                                active: on,
                                text_size: 12.0,
                            },
                        )
                        .on_hover_text(hover(k))
                        .clicked()
                        {
                            app.set_channel_fx(k);
                        }
                    }
                });
            }
        }
        FxLayout::Selector => {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("channel_fx")
                    .width((w - 8.0).max(60.0))
                    .selected_text(format!("FX: {}", cur.name()))
                    .show_ui(ui, |ui| {
                        for k in ChannelFx::ALL {
                            if ui
                                .selectable_label(k == cur, k.name())
                                .on_hover_text(hover(k))
                                .clicked()
                            {
                                app.set_channel_fx(k);
                            }
                        }
                    });
            });
        }
    }
}

fn master_section(app: &mut CrateDeckApp, ui: &mut egui::Ui, h: f32) {
    let sh = app.engine.shared.clone();
    let m = &sh.mixer;
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.label(
        RichText::new(tr("MASTER"))
            .size(12.0)
            .strong()
            .color(theme::TEXT),
    );
    let mut mv = m.master_volume.get() / 1.25;
    if widgets::knob(ui, &mut mv, 0.64, "LEVEL", false, theme::TEXT, KNOB).changed() {
        m.master_volume.set(mv * 1.25);
    }
    // The meter gives way to the channel effect bar below the strips.
    let meter_h = (h - 276.0).clamp(60.0, 194.0);
    let (r, _) = ui.allocate_exact_size(vec2(30.0, meter_h), Sense::hover());
    widgets::meter(ui, r, &app.master_meter);
    ui.add_space(2.0);
    ui.label(
        RichText::new(tr("PHONES"))
            .size(12.0)
            .strong()
            .color(theme::CUE),
    );
    let mut cm = m.cue_mix.get();
    if widgets::knob(ui, &mut cm, 0.0, "CUE/MST", true, theme::CUE, KNOB)
        .on_hover_text(tr("Kopfhörer: links nur Cue, rechts nur Master"))
        .changed()
    {
        m.cue_mix.set(cm);
    }
    let mut cv = m.cue_volume.get() / 1.25;
    if widgets::knob(ui, &mut cv, 0.64, "VOL", false, theme::CUE, KNOB).changed() {
        m.cue_volume.set(cv * 1.25);
    }
    let mut curve = m.xfader_curve.get();
    if widgets::knob(ui, &mut curve, 0.5, "X-CURVE", false, theme::TEXT_DIM, KNOB)
        .on_hover_text(tr("Crossfader-Kurve: links weich (linear), Mitte konstante Leistung, rechts scharf (Scratch)"))
        .changed()
    {
        m.xfader_curve.set(curve);
        app.cfg.crossfader_curve = curve;
    }
}

/// The two effect units.
pub fn fx_row(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let sh = app.engine.shared.clone();
    let w = ui.available_width();
    ui.horizontal(|ui| {
        for (u, fx) in sh.fx.iter().enumerate() {
            egui::Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width((w - 26.0 - SAMPLER_W - 18.0) / NUM_FX_UNITS as f32);
                    ui.set_height(52.0);
                    ui.horizontal_centered(|ui| {
                        let on = fx.enabled.get();
                        if widgets::dj_button(
                            ui,
                            &format!("FX {}", u + 1),
                            vec2(52.0, 40.0),
                            ButtonStyle {
                                color: theme::LOOP,
                                active: on,
                                text_size: 13.0,
                            },
                        )
                        .on_hover_text(tr("Effekt-Einheit ein/aus"))
                        .clicked()
                        {
                            fx.enabled.toggle();
                        }
                        ui.vertical(|ui| {
                            let kind = FxKind::from_u32(fx.kind.get());
                            egui::ComboBox::from_id_salt(("fxkind", u))
                                .width(100.0)
                                .selected_text(kind.name())
                                .show_ui(ui, |ui| {
                                    for k in FxKind::ALL {
                                        if ui.selectable_label(k == kind, k.name()).clicked() {
                                            fx.kind.set(k as u32);
                                        }
                                    }
                                });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let mask = fx.assign.get();
                                let stem_mask = fx.stem_mask.get();
                                for d in 0..NUM_DECKS {
                                    let bit = 1u32 << d;
                                    let a = mask & bit != 0;
                                    // Stems of this deck routed to the unit (if any):
                                    // shown as initials next to the deck letter.
                                    let stems = (stem_mask >> (4 * d)) & 0xF;
                                    let initials: String = (0..4)
                                        .filter(|k| stems & (1 << k) != 0)
                                        .map(|k| ["V", "D", "B", "M"][k])
                                        .collect();
                                    let label = format!("{}{}", deck_letter(d), initials);
                                    let r = widgets::dj_button(
                                        ui,
                                        &label,
                                        vec2(24.0 + 7.0 * initials.len() as f32, 18.0),
                                        ButtonStyle {
                                            color: theme::deck_color(d),
                                            active: a,
                                            text_size: 11.0,
                                        },
                                    )
                                    .on_hover_text(if stems != 0 {
                                        tf!(
                                            "FX {} nur auf Stems {} von Deck {} – Rechtsklick: Stems wählen",
                                            "FX {} only on stems {} of deck {} – right-click: choose stems",
                                            u + 1,
                                            initials,
                                            deck_letter(d)
                                        )
                                    } else {
                                        tf!(
                                            "FX {} auf Deck {} – Rechtsklick: nur einzelne Stems",
                                            "FX {} on deck {} – right-click: single stems only",
                                            u + 1,
                                            deck_letter(d)
                                        )
                                    });
                                    if r.clicked() {
                                        fx.assign.set(mask ^ bit);
                                    }
                                    r.context_menu(|ui| {
                                        ui.label(
                                            RichText::new(tf!(
                                                "FX {} – Stems von Deck {}",
                                                "FX {} – stems of deck {}",
                                                u + 1,
                                                deck_letter(d)
                                            ))
                                            .strong(),
                                        );
                                        for k in 0..4 {
                                            let b = 1u32 << (4 * d + k);
                                            let mut on = fx.stem_mask.get() & b != 0;
                                            if ui
                                                .checkbox(&mut on, tr(super::deck::STEM_LONG[k]))
                                                .changed()
                                            {
                                                let m = fx.stem_mask.get();
                                                fx.stem_mask.set(if on { m | b } else { m & !b });
                                                if on {
                                                    // Picking a stem routes the deck.
                                                    fx.assign.set(fx.assign.get() | bit);
                                                }
                                            }
                                        }
                                        ui.separator();
                                        if ui.button(tr("Ganzes Deck")).clicked() {
                                            let m = fx.stem_mask.get();
                                            fx.stem_mask.set(m & !(0xF << (4 * d)));
                                            ui.close_menu();
                                        }
                                        ui.label(
                                            RichText::new(tr(
                                                "Ohne fertige Stems wirkt der Effekt aufs ganze Deck.",
                                            ))
                                            .size(11.0)
                                            .color(theme::TEXT_DIM),
                                        );
                                    });
                                }
                                // Sampler channel as an FX target.
                                let sbit = core_audio::params::SAMPLER_FX_BIT;
                                let on = fx.assign.get() & sbit != 0;
                                if widgets::dj_button(
                                    ui,
                                    "S",
                                    vec2(20.0, 18.0),
                                    ButtonStyle {
                                        color: theme::LOOP,
                                        active: on,
                                        text_size: 11.0,
                                    },
                                )
                                .on_hover_text(tf!(
                                    "FX {} auf den Sampler",
                                    "FX {} on the sampler",
                                    u + 1
                                ))
                                .clicked()
                                {
                                    fx.assign.set(fx.assign.get() ^ sbit);
                                }
                            });
                        });
                        let kind = FxKind::from_u32(fx.kind.get());
                        let mut wet = fx.wet.get();
                        if widgets::knob(ui, &mut wet, 0.5, "MIX", false, theme::LOOP, 28.0)
                            .changed()
                        {
                            fx.wet.set(wet);
                        }
                        let mut prm = fx.param.get();
                        let bip = kind == FxKind::Filter;
                        if widgets::knob(
                            ui,
                            &mut prm,
                            0.5,
                            kind.param_name(),
                            bip,
                            theme::LOOP,
                            28.0,
                        )
                        .changed()
                        {
                            fx.param.set(prm);
                        }
                        // Beat multiplier.
                        let beats = fx.beats.get();
                        let idx = FX_BEATS
                            .iter()
                            .enumerate()
                            .min_by(|a, b| (a.1 - beats).abs().total_cmp(&(b.1 - beats).abs()))
                            .map(|(i, _)| i)
                            .unwrap_or(4);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(tr("BEATS")).size(10.0).color(theme::TEXT_DIM));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if widgets::dj_button(
                                    ui,
                                    "◀",
                                    vec2(20.0, 20.0),
                                    ButtonStyle {
                                        color: theme::TEXT,
                                        active: false,
                                        text_size: 10.0,
                                    },
                                )
                                .clicked()
                                {
                                    fx.beats.set(FX_BEATS[idx.saturating_sub(1)]);
                                }
                                let (r, _) =
                                    ui.allocate_exact_size(vec2(40.0, 20.0), Sense::hover());
                                ui.painter().rect_filled(r, 3.0, theme::WAVE_BG);
                                let txt = fx_beats_label(beats);
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    txt,
                                    FontId::monospace(12.0),
                                    theme::LOOP,
                                );
                                if widgets::dj_button(
                                    ui,
                                    "▶",
                                    vec2(20.0, 20.0),
                                    ButtonStyle {
                                        color: theme::TEXT,
                                        active: false,
                                        text_size: 10.0,
                                    },
                                )
                                .clicked()
                                {
                                    fx.beats.set(FX_BEATS[(idx + 1).min(FX_BEATS.len() - 1)]);
                                }
                            });
                        });
                    });
                });
        }
        // Sampler channel (not on the crossfader).
        egui::Frame::new()
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width(SAMPLER_W);
                ui.set_height(52.0);
                super::sampler_ui::sampler_channel(app, ui);
            });
    });
}

/// Width of the sampler channel in the effect row.
const SAMPLER_W: f32 = 250.0;

fn fx_beats_label(b: f32) -> String {
    if (b - 0.75).abs() < 1e-3 {
        "3/4".into()
    } else if b >= 1.0 {
        format!("{}", b as u32)
    } else {
        format!("1/{}", (1.0 / b).round() as u32)
    }
}

/// Crossfader side of a channel: left, thru (not on the crossfader), right.
fn xfader_assign(ui: &mut egui::Ui, p: &core_audio::params::DeckParams, d: usize) {
    use core_audio::params::XfaderAssign;
    let cur = XfaderAssign::from_u32(p.xfader_assign.get());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for (a, label, hint) in [
            (XfaderAssign::A, "L", tr("Crossfader links")),
            (XfaderAssign::Thru, "–", tr("Nicht am Crossfader (durch)")),
            (XfaderAssign::B, "R", tr("Crossfader rechts")),
        ] {
            if widgets::dj_button(
                ui,
                label,
                vec2(15.0, 15.0),
                ButtonStyle {
                    color: theme::deck_color(d),
                    active: cur == a,
                    text_size: 9.5,
                },
            )
            .on_hover_text(hint)
            .clicked()
            {
                p.xfader_assign.set(a as u32);
            }
        }
    });
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn mixer_is_wide_enough() {
        for w in [1280.0f32, 1920.0, 2560.0] {
            assert!(mixer_width(w, false) >= 320.0 || mixer_width(w, false) >= w * 0.24 - 0.5);
            assert!(mixer_width(w, true) >= 320.0);
            assert!(mixer_width(w, false) <= w * 0.4 + 0.5);
        }
        assert!(mixer_width(1920.0, false) >= 0.24 * 1920.0 - 0.5);
    }

    #[test]
    fn fx_labels_fit_or_become_a_selector() {
        let labels = ["Filter", "Dub Echo", "Space", "Noise", "Crush", "Pitch"];
        let w_big = mixer_width(1920.0, false) - 12.0;
        match fx_layout(w_big, &labels, 12.0, 4.0) {
            FxLayout::Buttons { cols } => {
                let bw = (w_big - 4.0 * (cols as f32 - 1.0)) / cols as f32;
                for l in labels {
                    assert!(text_width(l, 12.0) <= bw, "{l} is cut off");
                }
            }
            FxLayout::Selector => {}
        }
        assert!(matches!(
            fx_layout(60.0, &labels, 12.0, 4.0),
            FxLayout::Selector
        ));
    }
}
