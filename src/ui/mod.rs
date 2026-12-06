//! All views. Layout (top to bottom): menu/status bar, both detail
//! waveforms stacked, deck A | mixer | deck B, effect units, library.

pub mod airplay_ui;
pub mod automix_ui;
pub mod broadcast_ui;
pub mod browser;
pub mod columns;
pub mod components_tab;
pub mod deck;
pub mod hid_ui;
pub mod live_ui;
pub mod logo;
pub mod midi_ui;
pub mod mixer;
pub mod mixxx_ui;
pub mod models_tab;
pub mod netspk_ui;
pub mod sampler_extra;
pub mod sampler_ui;
pub mod sandbox_ui;
pub mod settings;
pub mod sidebar;
pub mod suggest;
pub mod sync_ui;
pub mod theme;
pub mod timecode_tab;
pub mod wave_style;
pub mod waveform;
pub mod widgets;

use crate::i18n::tr;
use eframe::egui::{self, vec2, Align, Color32, Layout, RichText};

use crate::app::CrateDeckApp;
use crate::config;
use crate::workers;

/// Draw the whole window.
pub fn draw(app: &mut CrateDeckApp, ctx: &egui::Context) {
    // Sampler pads register their screen area again this frame.
    app.sampler.pad_rects.clear();
    // Ctrl +/−/0 (built into egui) change the zoom too – keep the setting in sync.
    app.cfg.ui_zoom = ctx.zoom_factor();
    egui::TopBottomPanel::top("topbar")
        .exact_height(34.0)
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(ctx, |ui| top_bar(app, ui, ctx));

    egui::TopBottomPanel::top("waves")
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(ctx, |ui| waves(app, ui, ctx));

    egui::TopBottomPanel::bottom("statusbar")
        .exact_height(22.0)
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(egui::Margin::symmetric(8, 2)),
        )
        .show(ctx, |ui| status_bar(app, ui));

    egui::TopBottomPanel::bottom("library")
        .resizable(true)
        .default_height(340.0)
        .height_range(140.0..=700.0)
        .frame(
            egui::Frame::new()
                .fill(theme::PANEL)
                .inner_margin(egui::Margin::same(6)),
        )
        .show(ctx, |ui| {
            // Optional sampler bar at the top of the library area (View menu).
            if app.cfg.sampler_bar {
                sampler_ui::sampler_bar(app, ui);
                ui.add_space(4.0);
            }
            browser::browser(app, ui, ctx)
        });

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(ctx, |ui| {
            let area = ui.available_rect_before_wrap();
            let total_w = ui.available_width();
            let mixer_w = 330.0f32.min(total_w * 0.3);
            let deck_w = ((total_w - mixer_w - 16.0) / 2.0).max(200.0);
            let fx_h = 66.0;
            let h = (ui.available_height() - fx_h - 6.0).max(200.0);
            let four = app.cfg.decks() == 4;
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(deck_w, h), Layout::top_down(Align::Min), |ui| {
                    if four {
                        deck::side_tabs(app, ui, 0);
                    }
                    let d = app.ctl.side_deck(0);
                    deck::deck_panel(app, ui, d, ctx);
                });
                ui.allocate_ui_with_layout(vec2(mixer_w, h), Layout::top_down(Align::Min), |ui| {
                    mixer::mixer_panel(app, ui);
                });
                ui.allocate_ui_with_layout(vec2(deck_w, h), Layout::top_down(Align::Min), |ui| {
                    if four {
                        deck::side_tabs(app, ui, 1);
                    }
                    let d = app.ctl.side_deck(1);
                    deck::deck_panel(app, ui, d, ctx);
                });
            });
            let used =
                egui::Rect::from_min_max(area.min, egui::pos2(area.max.x, ui.min_rect().max.y));
            sandbox_ui::frame(app, ui, used);
            ui.add_space(4.0);
            mixer::fx_row(app, ui);
        });

    settings::settings_window(app, ctx);
    crate::library_io::windows(app, ctx);
    crate::tag_editor::window(app, ctx);
    crate::library_windows::windows(app, ctx);
    midi_ui::windows(app, ctx);
    mixxx_ui::windows(app, ctx);
    broadcast_ui::password_dialog(app, ctx);
    netspk_ui::monitor_window(app, ctx);
    airplay_ui::password_dialog(app, ctx);
    sandbox_ui::dialog(app, ctx);
    sandbox_ui::banner(app, ctx);
    browser::remove_dialog(app, ctx);
    sampler_extra::banks_window(app, ctx);
    sampler_extra::editor_window(app, ctx);
    about_window(app, ctx);
    crash_window(app, ctx);
    drag_preview(app, ctx);
}

fn top_bar(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal_centered(|ui| {
        // Logo: two overlapping "platters" with the shared lens, plus word mark.
        logo::logo(ui, 22.0).on_hover_text(format!(
            "{} {}",
            config::APP_NAME,
            env!("CARGO_PKG_VERSION")
        ));
        ui.add_space(10.0);
        ui.menu_button(tr("Datei"), |ui| {
            if ui
                .button(tr("Ordner importieren …"))
                .on_hover_text(tf!(
                    "Unterstützt: {AUDIO_FORMATS}",
                    "Supported: {AUDIO_FORMATS}"
                ))
                .clicked()
            {
                ui.close_menu();
                import_folder_dialog(app, ctx);
            }
            if ui
                .button(tr("Rekordbox-XML / Traktor-NML importieren …"))
                .clicked()
            {
                ui.close_menu();
                import_external_dialog(app, ctx);
            }
            if ui.button(tr("Demo-Tracks erzeugen")).clicked() {
                ui.close_menu();
                create_demo_tracks(app, ctx);
            }
            ui.separator();
            if ui
                .button(tr("Bibliothek exportieren …"))
                .on_hover_text(tr("JSON (alles) oder CSV (Track-Spalten), ganz oder nur die aktuelle Ansicht"))
                .clicked()
            {
                ui.close_menu();
                app.lib_io.export_open = true;
            }
            if ui.button(tr("Als rekordbox-XML exportieren …")).on_hover_text(tr("Alle Tracks, Playlists und Ordner mit Cues und Beatgrid")).clicked() {
                ui.close_menu();
                app.export_rekordbox(None);
            }
            if ui.button(tr("Ansicht als M3U8 exportieren …")).clicked() {
                ui.close_menu();
                let ids = app.browser.view.clone();
                app.export_m3u8("CrateDeck", &ids);
            }
            if ui.button(tr("Duplikate finden …")).clicked() {
                ui.close_menu();
                app.open_duplicates(false);
            }
            if ui
                .button(tr("CrateDeck sichern …"))
                .on_hover_text(tr("ZIP mit Bibliothek, Einstellungen, MIDI-Mappings und Sampler-Banken (ohne Musik und Stems)"))
                .clicked()
            {
                ui.close_menu();
                app.full_backup_dialog();
            }
            if ui.button(tr("Sicherung einspielen …")).clicked() {
                ui.close_menu();
                if let Some(f) = rfd::FileDialog::new().add_filter("ZIP", &["zip"]).pick_file() {
                    app.lib_io.confirm_full_restore = Some(f);
                }
            }
            ui.separator();
            if ui.button(tr("Beenden")).clicked() {
                ui.close_menu();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
        ui.menu_button(tr("Ansicht"), |ui| {
            zoom_controls(app, ui, ctx);
            ui.label(tr("Waveform-Ausschnitt (Sekunden)"));
            ui.add(egui::Slider::new(&mut app.cfg.waveform_seconds, 3.0..=30.0));
            ui.separator();
            // Plain selectable entries: a ComboBox inside a menu closes the
            // menu before the choice is made, so it never switched.
            ui.label(tr("Waveform-Stil"));
            for s in wave_style::WaveformStyle::ALL {
                ui.radio_value(&mut app.cfg.waveform_style, s, s.label());
            }
            ui.separator();
            ui.checkbox(&mut app.cfg.camelot, tr("Tonart als Camelot (8A) anzeigen"));
            ui.checkbox(
                &mut app.cfg.sampler_bar,
                tr("Sampler-Leiste über der Bibliothek"),
            );
            ui.separator();
            ui.label(tr("Sprache"));
            language_picker(app, ui, false);
        });
        if ui.button(tr("⚙ Einstellungen")).clicked() {
            app.settings.open = !app.settings.open;
        }
        if ui
            .button("?")
            .on_hover_text(tf!(
                "Über {} / Tastenkürzel",
                "About {} / shortcuts",
                config::APP_NAME
            ))
            .clicked()
        {
            app.about_open = !app.about_open;
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Record button.
            let rec = app.engine.recorder().is_recording();
            let shared = app.engine.shared.clone();
            let m = &shared.master;
            let rec_label = if rec {
                let secs = m.rec_frames.get() as f64 / app.engine.sample_rate().max(1) as f64;
                format!("REC {}", widgets::format_duration(secs))
            } else {
                "REC".to_string()
            };
            let r = widgets::dj_button(
                ui,
                &rec_label,
                vec2(96.0, 24.0),
                widgets::ButtonStyle {
                    color: theme::RED,
                    active: rec,
                    text_size: 12.5,
                },
            );
            if r.on_hover_text(tr("Master-Mix aufnehmen (WAV/FLAC)"))
                .clicked()
            {
                app.toggle_recording();
            }
            ui.add_space(4.0);
            broadcast_ui::on_air_button(app, ui);
            ui.add_space(4.0);
            sandbox_ui::button(app, ui);
            ui.add_space(6.0);
            // Audio health.
            let xr = m.xruns.get();
            let load = m.load.get();
            let xr_col = if xr > 0 { theme::RED } else { theme::TEXT_DIM };
            // Fixed-width, monospaced fields: changing numbers never shift
            // the layout (the whole bar used to jitter with the DSP load).
            fixed_label(
                ui,
                110.0,
                RichText::new(format!("Dropouts {xr:>4}"))
                    .monospace()
                    .size(11.5)
                    .color(xr_col),
            )
            .on_hover_text(tr("Erkannte Audio-Aussetzer seit Start (Details im Log)"));
            let load_col = if load > 0.8 {
                theme::RED
            } else if load > 0.5 {
                theme::CUE
            } else {
                theme::PLAY
            };
            fixed_label(
                ui,
                76.0,
                RichText::new(format!("DSP {:>3.0} %", (load * 100.0).min(999.0)))
                    .monospace()
                    .size(11.5)
                    .color(load_col),
            )
            .on_hover_text(if m.rt_priority.get() {
                tr("Auslastung des Audio-Callbacks – Audio-Thread mit Echtzeit-Priorität")
            } else {
                tr("Auslastung des Audio-Callbacks – normale Thread-Priorität")
            });
            if let Some(o) = app.engine.output() {
                let frames = m.block_frames.get();
                let lat = if frames > 0 {
                    frames as f32 * 1000.0 / o.sample_rate as f32
                } else {
                    o.latency_ms()
                };
                let col = if o.is_null() {
                    theme::CUE
                } else {
                    theme::TEXT_DIM
                };
                fixed_label(
                    ui,
                    150.0,
                    RichText::new(format!("{} Hz · {:>5.1} ms", o.sample_rate, lat))
                        .monospace()
                        .size(11.5)
                        .color(col),
                );
                fixed_label(
                    ui,
                    220.0,
                    RichText::new(crate::i18n::tr_str(&o.device))
                        .size(11.5)
                        .color(col),
                )
                .on_hover_text(o.device.clone());
            }
            airplay_ui::top_bar_label(app, ui);
            ui.add_space(8.0);
            let mut q = app.engine.shared.mixer.quantize.get();
            if widgets::toggle(ui, "QUANT", q, theme::LOOP, 58.0)
                .on_hover_text(tr("Hot Cues, Loops und Sprünge am Beatgrid ausrichten"))
                .clicked()
            {
                q = !q;
                app.engine.shared.mixer.quantize.set(q);
                app.cfg.quantize = q;
            }
            ui.add_space(6.0);
            sync_ui::top_bar(app, ui);
            automix_ui::header(app, ui);
            if app.engine.device_lost() {
                ui.add_space(6.0);
                if widgets::dj_button(
                    ui,
                    tr("Audiogerät getrennt – neu verbinden"),
                    vec2(250.0, 22.0),
                    widgets::ButtonStyle {
                        color: theme::RED,
                        active: true,
                        text_size: 11.0,
                    },
                )
                .on_hover_text(tr("Das Ausgabegerät ist nicht mehr erreichbar. Klicken, um es (oder das Standardgerät) neu zu öffnen."))
                .clicked()
                {
                    let ctx = ui.ctx().clone();
                    app.reconnect_audio(&ctx);
                }
            }
        });
    });
}

fn waves(app: &mut CrateDeckApp, ui: &mut egui::Ui, _ctx: &egui::Context) {
    let w = ui.available_width();
    // Four decks: the same total height, half per waveform.
    let count = app.cfg.decks();
    let h = if count == 4 { 33.0 } else { 78.0 };
    for d in 0..count {
        let (rect, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
        let mut st = waveform::WaveState::from_status(&app.engine.shared.deck_status[d]);
        st.pos = app.decks[d].disp_pos;
        st.grid_edit = app.decks[d].pad_mode == deck::PadMode::Grid;
        st.mix = app.mix_marks(d);
        st.rate = app.display_rate(d);
        st.show_grid = app.cfg.show_grid;
        // Sandbox: where the audience is, as a shadow line.
        if app.sandbox_on() {
            let master = &app.engine.master_view().deck_status[d];
            if master.track_id.get() == app.engine.shared.deck_status[d].track_id.get() {
                st.slip = Some(master.position.get());
                st.shadow_is_master = true;
            }
        }
        st.link_to = app
            .link_target(d)
            .filter(|_| app.mix_link.is_none() && app.engine.shared.deck_status[d].playing.get());
        let p = &app.engine.shared.decks[d];
        st.scratch = app.cfg.mouse_scratch
            && !p.vinyl.get()
            && (app.decks[d].scratch_mouse || app.engine.shared.deck_status[d].playing.get());
        let loading = app.decks[d].loading.clone();
        let colors = app.hot_colors[d];
        let seek = waveform::detail(
            ui,
            rect,
            d,
            app.decks[d].loaded.as_ref(),
            &st,
            app.cfg.waveform_seconds,
            &colors,
            loading.as_deref(),
            app.cfg.waveform_style,
        );
        // Mouse scratch: touch while held, let go when no longer held.
        let p = &app.engine.shared.decks[d];
        match seek {
            Some(waveform::WaveInput::Scratch { delta }) => {
                if !app.decks[d].scratch_mouse {
                    app.decks[d].scratch_mouse = true;
                    p.jog_touch.set(true);
                }
                if delta != 0.0 {
                    p.jog_delta.add(delta);
                }
            }
            _ if app.decks[d].scratch_mouse => {
                app.decks[d].scratch_mouse = false;
                p.jog_touch.set(false);
            }
            _ => {}
        }
        match seek {
            Some(waveform::WaveInput::Scratch { .. }) => {}
            Some(waveform::WaveInput::Seek(s)) => {
                app.engine.send(core_audio::Command::Seek {
                    deck: d,
                    seconds: s,
                });
            }
            Some(waveform::WaveInput::ShiftGrid { seconds, done }) => {
                app.grid_drag(d, seconds, done);
            }
            Some(waveform::WaveInput::MixPoint { out, at }) => app.set_mix_point(d, out, at),
            Some(waveform::WaveInput::Link) => app.toggle_link(d),
            None => {}
        }
        wave_info(app, ui, rect, d);
        grid_toggle(app, ui, rect, d);
        automix_ui::wave_progress(app, ui, rect, d);
        // Waveforms accept dropped tracks too.
        let resp = ui.interact(rect, ui.id().with(("wave_drop", d)), egui::Sense::hover());
        if let Some(id) = resp.dnd_release_payload::<library::TrackId>() {
            let ctx = ui.ctx().clone();
            app.load_track(d, *id, &ctx);
        }
        if d + 1 < count {
            ui.add_space(if count == 4 { 1.0 } else { 3.0 });
        }
    }
}

/// Small "GRID" toggle at the top left of a waveform (all decks together).
fn grid_toggle(app: &mut CrateDeckApp, ui: &mut egui::Ui, rect: egui::Rect, d: usize) {
    let r = egui::Rect::from_min_size(rect.left_top() + vec2(26.0, 4.0), vec2(34.0, 14.0));
    let resp = ui
        .interact(r, ui.id().with(("grid_toggle", d)), egui::Sense::click())
        .on_hover_text(tr(
            "Beatgrid in allen Waveforms ein/aus (im GRID-Modus immer sichtbar)",
        ));
    let on = app.cfg.show_grid;
    let p = ui.painter();
    let c = if on { theme::TEXT } else { theme::TEXT_DIM };
    p.rect_filled(
        r,
        2.0,
        if on {
            theme::PANEL_HI
        } else if resp.hovered() {
            theme::BUTTON_HOVER
        } else {
            theme::BG.gamma_multiply(0.7)
        },
    );
    p.rect_stroke(
        r,
        2.0,
        egui::Stroke::new(1.0_f32, if on { c } else { theme::BORDER }),
        egui::StrokeKind::Inside,
    );
    p.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        "GRID",
        egui::FontId::proportional(9.5),
        c,
    );
    if resp.clicked() {
        app.toggle_grid();
    }
}

fn status_bar(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        if let Some((msg, t, err)) = &app.status {
            if t.elapsed().as_secs() < 12 {
                ui.label(RichText::new(msg).size(11.5).color(if *err {
                    theme::RED
                } else {
                    theme::TEXT
                }));
            }
        }
        // Fixed slots (right to left) with monospaced, padded numbers: values
        // that change while playing never shift the other entries.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mono = |t: String, c: Color32| RichText::new(t).monospace().size(11.0).color(c);
            fixed_label(
                ui,
                STATUS_INFO_W,
                mono(
                    format!(
                        "{:>6} Tracks · UI {:>3.0} Hz",
                        app.library.len(),
                        app.ui_fps().clamp(0.0, 999.0)
                    ),
                    theme::TEXT_DIM,
                ),
            );
            let stem_jobs = app.stem_batch.pending();
            if stem_jobs > 0 {
                if ui
                    .small_button("✕")
                    .on_hover_text(tr("Stem-Berechnung abbrechen"))
                    .clicked()
                {
                    app.stem_batch.cancel();
                }
                fixed_label(
                    ui,
                    STATUS_STEMS_W,
                    mono(
                        tf!(
                            "Stems: {stem_jobs:>4} ausstehend · {:>3.0} %",
                            "Stems: {stem_jobs:>4} pending · {:>3.0} %",
                            app.stem_batch.current_progress() * 100.0
                        ),
                        theme::CUE,
                    ),
                )
                .on_hover_text(tf!(
                    "Verfahren: {}",
                    "Method: {}",
                    app.stem_batch.engine_name()
                ));
                ui.spinner();
            }
            if app.analyzer.pending > 0 {
                fixed_label(
                    ui,
                    STATUS_ANALYSIS_W,
                    mono(
                        tf!(
                            "Analyse: {:>5} ausstehend",
                            "Analysis: {:>5} pending",
                            app.analyzer.pending
                        ),
                        theme::CUE,
                    ),
                );
                ui.spinner();
            }
            if let Some((done, total)) = app.import_progress {
                let f = if total > 0 {
                    done as f32 / total as f32
                } else {
                    0.0
                };
                ui.add(
                    egui::ProgressBar::new(f)
                        .desired_width(STATUS_IMPORT_W)
                        .text(RichText::new(format!("Import {done:>6}/{total:<6}")).monospace()),
                );
            }
            if app.midi.conn.is_some() {
                fixed_label(
                    ui,
                    STATUS_MIDI_W,
                    mono(tr("MIDI verbunden").into(), theme::PLAY),
                );
            }
        });
    });
}

/// Language choice: system language or a fixed one. Radio buttons (a
/// ComboBox would close the "Ansicht" menu). `inline` lays them out in a row.
pub fn language_picker(app: &mut CrateDeckApp, ui: &mut egui::Ui, inline: bool) {
    let mut choice = app.cfg.language;
    let mut entries = |ui: &mut egui::Ui| {
        ui.radio_value(&mut choice, None, tr("Systemsprache"));
        for l in crate::i18n::Lang::ALL {
            ui.radio_value(&mut choice, Some(l), l.native_name());
        }
    };
    if inline {
        ui.horizontal(|ui| {
            ui.label(tr("Sprache:"));
            entries(ui);
        });
    } else {
        entries(ui);
    }
    if choice != app.cfg.language {
        app.cfg.language = choice;
        crate::i18n::apply(choice);
        if !app.demo_mode {
            app.cfg.save();
        }
        ui.ctx().request_repaint();
    }
}

/// Zoom range of the UI.
const ZOOM_MIN: f32 = 0.7;
const ZOOM_MAX: f32 = 1.6;
const ZOOM_PRESETS: [f32; 6] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5];

/// Zoom in the "Ansicht" menu. Changing the zoom rescales the whole UI –
/// including the slider under the mouse – so applying it while dragging
/// made the handle jump back and forth. The slider therefore only edits a
/// pending value (shown as %) and the zoom is applied when the mouse is
/// released; presets and −/+ apply immediately.
fn zoom_controls(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let id = egui::Id::new("zoom_pending");
    let mut z: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(app.cfg.ui_zoom);
    let mut apply = None;
    ui.label(format!("Zoom: {:.0} %", z * 100.0));
    ui.horizontal(|ui| {
        if ui.small_button("−").clicked() {
            apply = Some(app.cfg.ui_zoom - 0.05);
        }
        let r = ui.add(
            egui::Slider::new(&mut z, ZOOM_MIN..=ZOOM_MAX)
                .step_by(0.05)
                .show_value(false),
        );
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            apply = Some(z);
        }
        if ui.small_button("+").clicked() {
            apply = Some(app.cfg.ui_zoom + 0.05);
        }
    });
    ui.horizontal(|ui| {
        for p in ZOOM_PRESETS {
            let on = (app.cfg.ui_zoom - p).abs() < 0.01;
            if ui
                .selectable_label(on, format!("{:.0} %", p * 100.0))
                .clicked()
            {
                apply = Some(p);
            }
        }
    });
    if let Some(v) = apply {
        let v = (v.clamp(ZOOM_MIN, ZOOM_MAX) * 20.0).round() / 20.0;
        app.cfg.ui_zoom = v;
        ctx.set_zoom_factor(v);
        ui.data_mut(|d| d.remove::<f32>(id));
    } else if (z - app.cfg.ui_zoom).abs() > f32::EPSILON {
        ui.data_mut(|d| d.insert_temp(id, z));
    }
}

/// Widths of the status bar slots (JetBrains Mono 11 px ≈ 6.7 px per char).
const STATUS_INFO_W: f32 = 190.0;
const STATUS_STEMS_W: f32 = 240.0;
const STATUS_ANALYSIS_W: f32 = 180.0;
const STATUS_IMPORT_W: f32 = 190.0;
const STATUS_MIDI_W: f32 = 100.0;

/// Ask for a folder and import it.
pub fn import_folder_dialog(app: &mut CrateDeckApp, ctx: &egui::Context) {
    if let Some(folder) = rfd::FileDialog::new()
        .set_title(tr("Musikordner importieren"))
        .pick_folder()
    {
        let _ = ctx;
        app.ask_import_mode(folder);
    }
}

/// Ask for a Rekordbox/Traktor file and import it.
pub fn import_external_dialog(app: &mut CrateDeckApp, ctx: &egui::Context) {
    if let Some(f) = rfd::FileDialog::new()
        .set_title(tr("Rekordbox-XML oder Traktor-NML wählen"))
        .add_filter(tr("DJ-Bibliothek"), &["xml", "nml"])
        .pick_file()
    {
        workers::spawn_external(f, app.tx.clone(), ctx.clone());
    }
}

/// Write the demo tracks to the data folder and import them.
pub fn create_demo_tracks(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let dir = config::data_dir().join("Demo");
    match crate::demo::write_demo_files(&dir) {
        Ok(files) => {
            workers::spawn_scan_files(files, app.tx.clone(), ctx.clone());
            app.set_status(
                tf!(
                    "Demo-Tracks erzeugt in {}",
                    "Demo tracks created in {}",
                    dir.display()
                ),
                false,
            );
        }
        Err(e) => app.set_status(format!("Demo-Tracks: {e}"), true),
    }
}

fn drag_preview(app: &CrateDeckApp, ctx: &egui::Context) {
    let Some(id) = egui::DragAndDrop::payload::<library::TrackId>(ctx) else {
        return;
    };
    let Some(pos) = ctx.pointer_latest_pos() else {
        return;
    };
    let name = app
        .library
        .get(*id)
        .map(|t| t.display_name())
        .unwrap_or_default();
    egui::Area::new(egui::Id::new("drag_preview"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos + vec2(14.0, 10.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.label(RichText::new(format!("♪ {name}")).color(theme::TEXT));
                ui.label(
                    RichText::new(tr("Auf ein Deck oder eine Playlist ziehen"))
                        .size(10.5)
                        .color(theme::TEXT_DIM),
                );
            });
        });
}

/// Notice after a crash of the last run, with the path of the log.
fn crash_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let Some(n) = app.crash_notice.clone() else {
        return;
    };
    let mut close = false;
    egui::Window::new(tr("CrateDeck wurde unerwartet beendet"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.label(tr(
                "Beim letzten Mal ist CrateDeck abgestürzt. Ursache und Ablauf stehen in dieser Logdatei – bitte bei einer Fehlermeldung mitschicken:",
            ));
            ui.add_space(4.0);
            let path = n.log.display().to_string();
            ui.add(egui::Label::new(RichText::new(&path).monospace()).selectable(true));
            ui.label(RichText::new(&n.message).size(11.0).color(theme::TEXT_DIM));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(tr("Pfad kopieren")).clicked() {
                    ui.ctx().copy_text(path.clone());
                }
                if ui.button(tr("OK")).clicked() {
                    close = true;
                }
            });
        });
    if close {
        app.crash_notice = None;
    }
}

fn about_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    let mut open = app.about_open;
    egui::Window::new(tf!("Über {}", "About {}", config::APP_NAME))
        .id(egui::Id::new("about_window"))
        .open(&mut open)
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                logo::logo(ui, 40.0);
            });
            ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
            ui.label(tr(
                "Freie Software unter der GPL-3.0-or-later – ohne Gewährleistung.",
            ));
            ui.label(tr(
                "Plattformübergreifende DJ-Software in Rust (egui/wgpu, cpal, symphonia).",
            ));
            ui.separator();
            ui.label(RichText::new(tr("Wichtige Tastenkürzel")).strong());
            egui::Grid::new("about_keys").striped(true).show(ui, |ui| {
                for id in [
                    "deck1.play",
                    "deck1.cue",
                    "deck1.sync",
                    "deck1.load",
                    "deck2.play",
                    "deck2.cue",
                    "deck2.sync",
                    "deck2.load",
                    "library.search",
                    "master.record",
                ] {
                    if let (Some(a), Some(k)) = (
                        crate::shortcuts::Action::from_id(id),
                        app.cfg.shortcuts.get(id),
                    ) {
                        ui.label(a.label());
                        ui.label(RichText::new(k).monospace().color(theme::CUE));
                        ui.end_row();
                    }
                }
            });
            ui.label(
                RichText::new(tr(
                    "Alle Kürzel lassen sich unter Einstellungen → Tastatur ändern.",
                ))
                .color(theme::TEXT_DIM),
            );
            ui.separator();
            ui.label(tf!("Daten: {}", "Data: {}", config::data_dir().display()));
            ui.label(tf!(
                "Einstellungen: {}",
                "Settings: {}",
                config::config_dir().display()
            ));
        });
    app.about_open = open;
}

/// Colour for a key badge relative to the other deck's key.
pub fn key_color(key: &str, other: Option<&str>) -> Color32 {
    use analysis::key::Compatibility;
    let Some(k) = analysis::MusicalKey::parse(key) else {
        return theme::TEXT_DIM;
    };
    let Some(o) = other.and_then(analysis::MusicalKey::parse) else {
        return theme::TEXT;
    };
    match k.compatibility(&o) {
        Compatibility::Perfect | Compatibility::Compatible => theme::PLAY,
        Compatibility::Energy => theme::CUE,
        Compatibility::Clash => theme::RED,
    }
}

/// Key text in the configured notation.
pub fn key_text(key: &str, camelot: bool) -> String {
    if camelot {
        return key.to_string();
    }
    analysis::MusicalKey::parse(key)
        .map(|k| k.name())
        .unwrap_or_else(|| key.to_string())
}

/// Audio file formats that can be imported and played.
pub const AUDIO_FORMATS: &str = "MP3, FLAC, WAV, AIFF, AAC/M4A/MP4 (AAC & ALAC), OGG Vorbis";
/// Foreign DJ libraries that can be imported.
pub const LIBRARY_FORMATS: &str = "Rekordbox-XML (.xml), Traktor-Sammlung (.nml)";

/// Show the supported import formats.
pub fn formats_info(ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tf!(
            "Audioformate: {AUDIO_FORMATS}",
            "Audio formats: {AUDIO_FORMATS}"
        ))
        .color(theme::TEXT_DIM),
    );
    ui.label(
        RichText::new(tf!(
            "DJ-Bibliotheken: {LIBRARY_FORMATS} – inkl. BPM, Beatgrid, Tonart, Cues und Playlists",
            "DJ libraries: {LIBRARY_FORMATS} – incl. BPM, beatgrid, key, cues and playlists"
        ))
        .color(theme::TEXT_DIM),
    );
}

/// A label in a box of fixed width (right-aligned, truncated), so values
/// that change every frame never move the surrounding layout.
fn fixed_label(ui: &mut egui::Ui, width: f32, text: RichText) -> egui::Response {
    ui.allocate_ui_with_layout(
        vec2(width, 20.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.set_max_width(width);
            ui.add(egui::Label::new(text).truncate())
        },
    )
    .inner
}

/// Info chip on a detail waveform: BPM, key and sync state of the deck.
fn wave_info(app: &CrateDeckApp, ui: &egui::Ui, rect: egui::Rect, d: usize) {
    if app.decks[d].loaded.is_none() {
        return;
    }
    let st = &app.engine.shared.deck_status[d];
    let bpm = st.bpm.get();
    let mut parts: Vec<(String, Color32)> = Vec::new();
    if bpm > 0.0 {
        parts.push((format!("{bpm:.2} BPM"), theme::TEXT));
    }
    if let Some(pk) = app.played_key(d) {
        // Played key (key shift + tempo) against the other deck's played key.
        let other = app.other_played_camelot(d);
        let played = pk.played.camelot_string();
        let approx = if pk.approximate() { "≈" } else { "" };
        parts.push((
            format!("{approx}{}", key_text(&played, app.cfg.camelot)),
            key_color(&played, other.as_deref()),
        ));
    }
    if st.sync.get() {
        let label = if st.leader.get() { "MASTER" } else { "SYNC" };
        parts.push((label.to_string(), theme::deck_color(d)));
    }
    if parts.is_empty() {
        return;
    }
    let painter = ui.painter_at(rect);
    let font = theme::semibold(12.0);
    // Measure, then draw right-aligned with a translucent backing.
    let galleys: Vec<_> = parts
        .iter()
        .map(|(s, c)| painter.layout_no_wrap(s.clone(), font.clone(), *c))
        .collect();
    let gap = 10.0;
    let width: f32 =
        galleys.iter().map(|g| g.size().x).sum::<f32>() + gap * (galleys.len() as f32 - 1.0);
    let h = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max);
    let top_right = rect.right_top() + vec2(-8.0, 6.0);
    let bg = egui::Rect::from_min_max(
        egui::pos2(top_right.x - width - 12.0, top_right.y - 2.0),
        egui::pos2(top_right.x + 4.0, top_right.y + h + 2.0),
    );
    painter.rect_filled(bg, 4.0, Color32::from_black_alpha(170));
    let mut x = bg.left() + 8.0;
    for g in galleys {
        let w = g.size().x;
        painter.galley(egui::pos2(x, top_right.y), g, theme::TEXT);
        x += w + gap;
    }
}

/// "Decks: 2 / 4" (View menu and settings). Going back to two decks pauses
/// C and D (they stay loaded).
pub fn deck_count_picker(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(tr("Anzahl Decks:"));
        let mut n = app.cfg.decks() as u8;
        let a = ui.radio_value(&mut n, 2, "2");
        let b = ui.radio_value(&mut n, 4, "4");
        if (a.changed() || b.changed()) && n != app.cfg.deck_count {
            app.set_deck_count(n);
        }
    });
}

impl CrateDeckApp {
    /// Switch between two and four decks (saved in the config).
    pub fn set_deck_count(&mut self, n: u8) {
        self.cfg.deck_count = if n >= 4 { 4 } else { 2 };
        let four = self.cfg.decks() == 4;
        self.ctl.state.four_decks.set(four);
        if !four {
            for d in 2..core_audio::NUM_DECKS {
                self.engine.send(core_audio::Command::Pause(d));
            }
            for l in &self.ctl.state.layer {
                l.set(false);
            }
        }
        if !self.demo_mode {
            self.cfg.save();
        }
        self.invalidate_view();
    }
}
