//! Sampler pads (pad mode in every deck, optional bar above the library)
//! and the sampler channel in the mixer row.

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke};

use core_audio::params::SAMPLER_SLOTS;
use core_audio::Command;
use library::HOT_CUE_COLORS;

use super::theme;
use super::widgets::{self, ButtonStyle};
use crate::app::CrateDeckApp;
use crate::i18n::tr;
use crate::sampler::{Mode, BEAT_CHOICES};

fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// One sampler pad. Press = trigger, release = gate release; empty pad:
/// click opens the file dialog; right-click: slot menu; drop a library track
/// (or a file from the file manager) onto it to load it.
pub fn sampler_pad(app: &mut CrateDeckApp, ui: &mut egui::Ui, slot: usize, size: egui::Vec2) {
    let ctx = ui.ctx().clone();
    let st = &app.engine.shared.sampler_status.slots[slot];
    let (loaded, playing, waiting, pos) = (
        st.loaded.get(),
        st.playing.get(),
        st.waiting.get(),
        st.position.get(),
    );
    let def = app.sampler.bank.slots[slot].clone();
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    app.sampler.pad_rects.push((slot, rect));
    let color = rgb(def.color);
    let loading = app.sampler.loading[slot];
    let problem = app.sampler.problem[slot].clone();
    // Background: slot colour when loaded, brighter while playing; a waiting
    // (quantized) sample blinks.
    let time = ctx.input(|i| i.time);
    let blink = waiting && (time * 4.0).fract() < 0.5;
    let fill = if !loaded {
        if resp.hovered() {
            theme::BUTTON_HOVER
        } else {
            theme::BUTTON
        }
    } else if playing || blink {
        color
    } else {
        color.gamma_multiply(0.35)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, fill);
    let stroke = if problem.is_some() {
        Stroke::new(1.5_f32, theme::RED)
    } else if loaded {
        Stroke::new(1.0_f32, color)
    } else {
        Stroke::new(1.0_f32, theme::BORDER)
    };
    painter.rect_stroke(rect, 5.0, stroke, egui::StrokeKind::Inside);
    let text_col = if loaded && (playing || blink) {
        theme::BG
    } else if loaded {
        theme::TEXT
    } else {
        theme::TEXT_DIM
    };
    // Slot number and mode symbol.
    painter.text(
        rect.left_top() + vec2(4.0, 2.0),
        Align2::LEFT_TOP,
        format!("{}", slot + 1),
        FontId::monospace(9.0),
        text_col,
    );
    if loaded {
        let sym = if def.sync && def.mode == Mode::Loop {
            format!("{} SYNC", def.mode.symbol())
        } else {
            def.mode.symbol().to_string()
        };
        painter.text(
            rect.right_top() + vec2(-4.0, 2.0),
            Align2::RIGHT_TOP,
            sym,
            FontId::proportional(8.5),
            text_col,
        );
    }
    let label = if loading {
        "…".to_string()
    } else if !def.name.is_empty() {
        def.name.clone()
    } else if problem.is_some() {
        "!".to_string()
    } else {
        "+".to_string()
    };
    let galley = painter.layout(
        label,
        FontId::proportional(11.5),
        text_col,
        rect.width() - 8.0,
    );
    let gpos = rect.center() - galley.size() * 0.5;
    painter.galley(gpos, galley, text_col);
    // Progress bar.
    if playing {
        let bar = Rect::from_min_size(
            pos2(rect.left() + 3.0, rect.bottom() - 4.0),
            vec2((rect.width() - 6.0) * pos, 2.0),
        );
        painter.rect_filled(bar, 1.0, theme::BG.gamma_multiply(0.8));
        ctx.request_repaint();
    }
    if waiting {
        ctx.request_repaint();
    }
    // Drag the pad onto another pad: swap (Ctrl/Cmd: copy). Starting a
    // drag stops the sound that the press started.
    if resp.drag_started() && loaded {
        resp.dnd_set_drag_payload(crate::sampler_banks::SlotDrag(slot));
        app.engine.send(Command::SamplerStop(slot));
    }
    if let Some(from) = resp.dnd_release_payload::<crate::sampler_banks::SlotDrag>() {
        let copy = ui.input(|i| i.modifiers.command);
        app.sampler_slot_drop(from.0, slot, copy, &ctx);
    }
    // A sample from the sample list.
    if let Some(s) = resp.dnd_release_payload::<super::sampler_extra::SampleDrop>() {
        app.sampler_set_file(slot, s.0.clone(), None, None, &ctx);
    }
    if resp
        .dnd_hover_payload::<crate::sampler_banks::SlotDrag>()
        .is_some()
        || resp
            .dnd_hover_payload::<super::sampler_extra::SampleDrop>()
            .is_some()
    {
        ui.painter().rect_stroke(
            rect,
            5.0,
            Stroke::new(2.0_f32, theme::TEXT),
            egui::StrokeKind::Outside,
        );
    }
    // Drag a library track onto the pad.
    if let Some(id) = resp.dnd_release_payload::<library::TrackId>() {
        if let Err(e) = app.sampler_set_track(slot, *id, &ctx) {
            app.set_status(e, true);
        }
    }
    // Press / release (gate needs both).
    let down = resp.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down());
    let was = app.sampler.held[slot];
    if down && !was {
        app.sampler.held[slot] = true;
        if loaded {
            app.engine.send(Command::SamplerTrigger(slot));
        }
    } else if !down && was {
        app.sampler.held[slot] = false;
        if loaded {
            app.engine.send(Command::SamplerRelease(slot));
        }
    }
    if resp.clicked() && !loaded && !loading {
        app.sampler_pick_file(slot, &ctx);
    }
    let hover = match &problem {
        Some(p) => p.clone(),
        None if loaded => format!(
            "{} · {}{} · {:.0} % – {}",
            def.mode.label(),
            if def.sync { "Sync · " } else { "" },
            tf!("{} Beats", "{} beats", def.beats),
            def.volume * 100.0,
            tr("Rechtsklick: Einstellungen")
        ),
        None => tr("Leer – Klick: Sample laden, Track oder Datei hierher ziehen").to_string(),
    };
    resp.on_hover_text(hover)
        .context_menu(|ui| slot_menu(app, ui, slot));
}

/// Right-click menu of a slot.
fn slot_menu(app: &mut CrateDeckApp, ui: &mut egui::Ui, slot: usize) {
    let ctx = ui.ctx().clone();
    ui.label(RichText::new(format!("Sampler {}", slot + 1)).strong());
    if ui.button(tr("Sample laden …")).clicked() {
        ui.close_menu();
        app.sampler_pick_file(slot, &ctx);
    }
    if app.sampler.bank.slots[slot].path.is_some() && ui.button(tr("Bearbeiten …")).clicked() {
        ui.close_menu();
        app.sampler_edit(slot);
    }
    if let Some(p) = app.sampler.bank.slots[slot]
        .path
        .clone()
        .filter(|p| !p.is_file())
    {
        if ui.button(tr("Datei suchen …")).clicked() {
            ui.close_menu();
            app.sampler_relink(&p, &ctx);
        }
    }
    for d in 0..core_audio::NUM_DECKS {
        let active = app.engine.shared.deck_status[d].loop_active.get();
        if ui
            .add_enabled(
                active,
                egui::Button::new(tf!(
                    "Loop aus Deck {} übernehmen",
                    "Take the loop from deck {}",
                    crate::shortcuts::deck_letter(d)
                )),
            )
            .clicked()
        {
            ui.close_menu();
            let r = if app.capture.deck_loop_as_file {
                app.sampler_deck_loop_to_file(slot, d)
            } else {
                app.sampler_from_deck(slot, d, &ctx)
            };
            if let Err(e) = r {
                app.set_status(e, true);
            }
        }
    }
    ui.checkbox(
        &mut app.capture.deck_loop_as_file,
        tr("Loop als eigene Datei sichern (unabhängig vom Track)"),
    );
    ui.separator();
    let mut changed = false;
    let def = &mut app.sampler.bank.slots[slot];
    ui.horizontal(|ui| {
        for m in [Mode::OneShot, Mode::Gate, Mode::Loop] {
            changed |= ui.radio_value(&mut def.mode, m, m.label()).changed();
        }
    });
    changed |= ui
        .checkbox(
            &mut def.sync,
            tr("Sync: Loop auf das Master-Tempo strecken"),
        )
        .changed();
    ui.horizontal(|ui| {
        ui.label(tr("Länge:"));
        for b in BEAT_CHOICES {
            changed |= ui
                .selectable_value(&mut def.beats, b, format!("{b}"))
                .changed();
        }
        ui.label("Beats");
    });
    ui.horizontal(|ui| {
        ui.label(tr("Lautstärke:"));
        changed |= ui
            .add(egui::Slider::new(&mut def.volume, 0.0..=1.0).show_value(false))
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label(tr("Name:"));
        changed |= ui
            .add(egui::TextEdit::singleline(&mut def.name).desired_width(140.0))
            .changed();
    });
    ui.horizontal(|ui| {
        for c in HOT_CUE_COLORS {
            let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
            ui.painter().rect_filled(r, 3.0, rgb(c));
            if def.color == c {
                ui.painter().rect_stroke(
                    r,
                    3.0,
                    Stroke::new(2.0_f32, theme::TEXT),
                    egui::StrokeKind::Outside,
                );
            }
            if resp.clicked() {
                def.color = c;
                changed = true;
            }
        }
    });
    if changed {
        app.sampler_apply_params(slot);
        app.sampler_save();
    }
    ui.separator();
    if app.sampler.bank.slots[slot].path.is_some() {
        ui.menu_button(tr("In Bank kopieren …"), |ui| {
            let active = app.sampler.bank.name.clone();
            for b in crate::sampler::Bank::list_in(&crate::sampler::Bank::dir()) {
                if b != active && ui.button(&b).clicked() {
                    ui.close_menu();
                    app.sampler_save();
                    app.sampler_copy_to_bank(slot, &b);
                }
            }
        });
    }
    if ui.button(tr("Slot leeren")).clicked() {
        ui.close_menu();
        app.engine.send(Command::SamplerStop(slot));
        app.sampler_clear(slot, &ctx);
    }
}

/// Secondary row of the sampler pad mode: page switch, stop all, bank.
pub fn sampler_row(app: &mut CrateDeckApp, ui: &mut egui::Ui, w: f32) {
    let small = |active| ButtonStyle {
        color: theme::LOOP,
        active,
        text_size: 11.0,
    };
    let bw = (w - 12.0) / 5.0;
    for (p, label) in [(0usize, "1–8"), (1, "9–16")] {
        if widgets::dj_button(ui, label, vec2(bw, 20.0), small(app.sampler.page == p))
            .on_hover_text(tr("Sampler-Seite"))
            .clicked()
        {
            app.sampler.page = p;
        }
    }
    if widgets::dj_button(ui, "STOP", vec2(bw, 20.0), small(false))
        .on_hover_text(tr("Alle Samples stoppen"))
        .clicked()
    {
        app.engine.send(Command::SamplerStopAll);
    }
    super::sampler_extra::rec_button(app, ui, bw);
    bank_menu(app, ui, bw);
}

/// Bank switcher (menu button with the bank name).
pub fn bank_menu(app: &mut CrateDeckApp, ui: &mut egui::Ui, width: f32) {
    let ctx = ui.ctx().clone();
    let name = app.sampler.bank.name.clone();
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.menu_button(RichText::new(format!("{name} …")).size(11.0), |ui| {
            ui.label(RichText::new(tr("Sampler-Bank")).strong());
            if ui.button(tr("Banken verwalten …")).clicked() {
                ui.close_menu();
                app.sampler.banks_open = true;
            }
            ui.separator();
            let mut banks = crate::sampler::Bank::list_in(&crate::sampler::Bank::dir());
            if !banks.contains(&name) {
                banks.push(name.clone());
            }
            for b in banks {
                if ui.radio(b == name, &b).clicked() && b != name {
                    ui.close_menu();
                    app.sampler_switch_bank(&b, &ctx);
                    return;
                }
            }
            ui.separator();
            let text = app.sampler.new_bank.get_or_insert_with(String::new);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(text)
                        .hint_text(tr("Neue Bank …"))
                        .desired_width(110.0),
                );
            });
            let new_name = text.trim().to_string();
            if ui
                .add_enabled(!new_name.is_empty(), egui::Button::new(tr("Anlegen")))
                .clicked()
            {
                app.sampler.new_bank = None;
                ui.close_menu();
                app.sampler_switch_bank(&new_name, &ctx);
            }
        });
    });
}

/// All 16 pads in one row (optional bar above the library).
pub fn sampler_bar(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let w = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(
            RichText::new("SAMPLER")
                .size(11.0)
                .strong()
                .color(theme::TEXT_DIM),
        );
        let pad_w = ((w - 200.0) / SAMPLER_SLOTS as f32 - 3.0).max(30.0);
        for k in 0..SAMPLER_SLOTS {
            sampler_pad(app, ui, k, vec2(pad_w, 30.0));
        }
        if widgets::dj_button(
            ui,
            "STOP",
            vec2(44.0, 30.0),
            ButtonStyle {
                color: theme::LOOP,
                active: false,
                text_size: 11.0,
            },
        )
        .on_hover_text(tr("Alle Samples stoppen"))
        .clicked()
        {
            app.engine.send(Command::SamplerStopAll);
        }
        bank_menu(app, ui, 90.0);
    });
}

/// Sampler channel (mixer row): volume, filter, PFL, meter, stop all.
pub fn sampler_channel(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    let sh = app.engine.shared.clone();
    let sp = &sh.sampler;
    ui.horizontal_centered(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new("SAMPLER")
                    .size(11.0)
                    .strong()
                    .color(theme::LOOP),
            );
            if widgets::dj_button(
                ui,
                "STOP",
                vec2(52.0, 20.0),
                ButtonStyle {
                    color: theme::LOOP,
                    active: false,
                    text_size: 11.0,
                },
            )
            .on_hover_text(tr("Alle Samples stoppen"))
            .clicked()
            {
                app.engine.send(Command::SamplerStopAll);
            }
        });
        let mut v = sp.volume.get();
        if widgets::knob(ui, &mut v, 0.8, "VOL", false, theme::LOOP, 28.0)
            .on_hover_text(tr("Sampler-Lautstärke"))
            .changed()
        {
            sp.volume.set(v);
        }
        let mut f = (sp.filter.get() + 1.0) * 0.5;
        if widgets::knob(ui, &mut f, 0.5, "FILTER", true, theme::TEXT, 28.0)
            .on_hover_text(tr("Links: Low-Pass, rechts: High-Pass, Mitte: aus"))
            .changed()
        {
            let x = f * 2.0 - 1.0;
            sp.filter.set(if x.abs() < 0.02 { 0.0 } else { x });
        }
        let pfl = sp.pfl.get();
        if widgets::dj_button(
            ui,
            "PFL",
            vec2(36.0, 22.0),
            ButtonStyle {
                color: theme::CUE,
                active: pfl,
                text_size: 11.0,
            },
        )
        .on_hover_text(tr("Vorhören (PFL)"))
        .clicked()
        {
            sp.pfl.set(!pfl);
        }
        // Meter.
        let lvl = widgets::meter_fraction(app.sampler_meter);
        let (r, _) = ui.allocate_exact_size(vec2(6.0, 40.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, theme::METER_BG);
        let h = r.height() * lvl;
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(r.left(), r.bottom() - h), r.right_bottom()),
            2.0,
            theme::PLAY,
        );
    });
}
