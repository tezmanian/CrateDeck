//! Settings window: audio device, MIDI (learn + mappings), keyboard
//! shortcuts, library/analysis and recording.

use crate::i18n::tr;
use eframe::egui::{self, RichText};

use core_audio::{output, AudioConfig, RecordFormat};

use super::theme;
use super::timecode_tab::timecode_tab;
use crate::app::CrateDeckApp;
use crate::config;
use crate::control::continuous_targets;
use crate::shortcuts::{default_shortcuts, Action};

/// Settings pages, shown in the sidebar (grouped).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    General,
    AudioOut,
    Inputs,
    Mixer,
    Decks,
    Timecode,
    Library,
    Stems,
    Controller,
    Keyboard,
    Sampler,
    Record,
    Streaming,
    Sync,
    System,
}

impl Page {
    pub const ALL: [Page; 15] = [
        Page::General,
        Page::AudioOut,
        Page::Inputs,
        Page::Mixer,
        Page::Decks,
        Page::Timecode,
        Page::Sampler,
        Page::Library,
        Page::Stems,
        Page::Controller,
        Page::Keyboard,
        Page::Record,
        Page::Streaming,
        Page::Sync,
        Page::System,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Page::General => "Allgemein",
            Page::AudioOut => "Audio-Ausgang",
            Page::Inputs => "Eingänge",
            Page::Mixer => "Mixer",
            Page::Decks => "Decks",
            Page::Timecode => "Timecode",
            Page::Library => "Bibliothek",
            Page::Stems => "Stems & KI",
            Page::Controller => "Controller",
            Page::Keyboard => "Tastatur",
            Page::Sampler => "Sampler",
            Page::Record => "Aufnahme",
            Page::Streaming => "Streaming",
            Page::Sync => "Sync",
            Page::System => "System",
        }
    }
    pub fn group(self) -> &'static str {
        match self {
            Page::General => "Allgemein",
            Page::System => "System",
            Page::AudioOut | Page::Inputs | Page::Mixer => "Audio",
            Page::Decks | Page::Timecode | Page::Sampler => "Auflegen",
            Page::Library | Page::Stems => "Musik",
            Page::Controller | Page::Keyboard => "Steuerung",
            Page::Record | Page::Streaming | Page::Sync => "Senden & Sync",
        }
    }
}

/// One searchable settings section: page, section key and search words
/// (lower case, German and English). Every section lives on exactly one page.
pub struct Entry {
    pub page: Page,
    pub section: &'static str,
    pub title: &'static str,
    pub keywords: &'static str,
}

const fn e(
    page: Page,
    section: &'static str,
    title: &'static str,
    keywords: &'static str,
) -> Entry {
    Entry {
        page,
        section,
        title,
        keywords,
    }
}

pub const INDEX: &[Entry] = &[
    e(Page::General, "language", "Sprache", "sprache language deutsch english"),
    e(Page::General, "zoom", "Bedienoberfläche", "zoom skalierung größe ui"),
    e(Page::General, "wave", "Wellenform", "wellenform waveform farbe style"),
    e(Page::AudioOut, "audio", "Audio-Ausgang", "audio treiber driver gerät device samplerate puffer buffer latenz asio wasapi kopfhörer phones master split kein audiogerät"),
    e(Page::Inputs, "inputs", "Eingänge", "eingang input kanal mikrofon mic live zuordnung"),
    e(Page::Mixer, "eq", "EQ-Modell", "eq kill isolator equalizer"),
    e(Page::Mixer, "mic", "Mikrofon & Talkover", "mikrofon mic talkover schwelle absenkung pegel"),
    e(Page::Decks, "decks", "Deck-Verhalten", "decks anzahl pitch bereich keylock key sync auto-gain lufs quantize quantisierung"),
    e(Page::Decks, "sandbox", "Sandbox", "sandbox cue wechsel"),
    e(Page::Timecode, "timecode", "Timecode-Vinyl", "timecode vinyl dvs 45 rpm richtung modus signal"),
    e(Page::Library, "folders", "Ordner & Import", "ordner import rekordbox traktor überwachen"),
    e(Page::Library, "analysis", "Analyse", "analyse bpm phrasen hot cues"),
    e(Page::Library, "storage", "Datenbank & Sicherungen", "datenbank sqlite sicherung backup"),
    e(Page::Stems, "stems", "Stems & KI", "stems ki modelle demucs trennen vorberechnen"),
    e(Page::Controller, "midi", "MIDI / HID", "midi hid controller mapping mixxx jog scratch monitor"),
    e(Page::Keyboard, "keys", "Tastaturkürzel", "tastatur shortcut kürzel taste"),
    e(Page::Sampler, "sampler", "Sampler", "sampler slots pads"),
    e(Page::Record, "record", "Aufnahme", "aufnahme record wav flac"),
    e(Page::Streaming, "speakers", "Netzwerk-Lautsprecher", "sonos upnp dlna lautsprecher speakers netzwerk"),
    e(Page::Streaming, "broadcast", "Live senden", "go live on air stream server broadcast icecast"),
    e(Page::Sync, "sync", "Link & MIDI-Clock", "link ableton midi clock sync tempo"),
    e(Page::System, "mcp", "MCP-Server", "mcp ki assistent claude server port"),
    e(Page::System, "components", "Komponenten", "komponenten modelle download status"),
];

/// Entries matching a search text (every word must occur).
pub fn search(query: &str) -> Vec<&'static Entry> {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    INDEX
        .iter()
        .filter(|e| {
            let hay = format!("{} {} {}", e.title, e.keywords, e.page.title()).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}

impl CrateDeckApp {
    /// Open the settings on a page and scroll to a section.
    pub fn open_settings(&mut self, page: Page, focus: Option<&'static str>) {
        self.settings.open = true;
        self.settings.page = page;
        self.settings.focus = focus;
    }
}

/// A titled card around one settings section.
fn card(ui: &mut egui::Ui, title: &'static str, body: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
        .corner_radius(6)
        .inner_margin(egui::Margin::same(12));
    // Frame width = content + inner margin + border: subtract both so the
    // card never grows wider than the space it is given.
    let inner = (ui.available_width() - frame.total_margin().sum().x).max(0.0);
    let avail = ui.available_width();
    let shown = frame.show(ui, |ui| {
        ui.set_width(inner);
        ui.label(RichText::new(tr(title)).strong().size(14.0));
        ui.add_space(6.0);
        body(ui);
    });
    if shown.response.rect.width() > avail + 1.0 {
        tracing::warn!(
            "Karte {title}: {:.0} px zu breit",
            shown.response.rect.width() - avail
        );
    }
    ui.add_space(8.0);
}

/// One form row: label left (fixed width), control right.
fn row(ui: &mut egui::Ui, label: &'static str, control: impl FnOnce(&mut egui::Ui)) {
    ui.label(tr(label));
    ui.horizontal(|ui| control(ui));
    ui.end_row();
}

/// Two-column grid (label 180 px, control right).
fn form(ui: &mut egui::Ui, id: &str, rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(180.0)
        .spacing([12.0, 8.0])
        .show(ui, rows);
}

/// Content of the selected page. Existing sections are reused unchanged.
fn page_content(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    match app.settings.page {
        Page::General => {
            card(ui, "Sprache und Decks", |ui| {
                form(ui, "general_grid", |ui| {
                    row(ui, "Sprache", |ui| super::language_picker(app, ui, false));
                    row(ui, "Anzahl Decks", |ui| {
                        let mut n = app.cfg.decks() as u8;
                        let a = ui.radio_value(&mut n, 2, "2");
                        let b = ui.radio_value(&mut n, 4, "4");
                        if (a.changed() || b.changed()) && n != app.cfg.deck_count {
                            app.set_deck_count(n);
                        }
                    });
                });
            });
            card(ui, "Ansicht", |ui| {
                form(ui, "view_grid", |ui| {
                    row(ui, "Waveform-Stil", |ui| {
                        super::wave_style::style_picker(ui, &mut app.cfg.waveform_style);
                    });
                    row(ui, "UI-Zoom", |ui| {
                        ui.vertical(|ui| super::zoom_controls(app, ui, ctx));
                    });
                });
            });
        }
        Page::AudioOut => card(ui, "Audio-Ausgang", |ui| audio_tab(app, ui, ctx)),
        Page::Inputs => card(ui, "Eingänge", |ui| {
            super::live_ui::inputs_section(app, ui)
        }),
        Page::Mixer => {
            card(ui, "EQ-Modell", |ui| eq_model_settings(app, ui));
            card(ui, "Mikrofon & Talkover", |ui| {
                super::live_ui::settings_block(app, ui)
            });
        }
        Page::Decks => card(ui, "Deck-Verhalten", |ui| decks_settings(app, ui)),
        Page::Timecode => card(ui, "Timecode-Vinyl", |ui| timecode_tab(app, ui)),
        Page::Library => card(ui, "Bibliothek", |ui| library_tab(app, ui, ctx)),
        Page::Stems => card(ui, "Stems & KI", |ui| {
            stems_page(app, ui);
        }),
        Page::Controller => card(ui, "MIDI / HID", |ui| midi_tab(app, ui, ctx)),
        Page::Keyboard => card(ui, "Tastaturkürzel", |ui| keys_tab(app, ui)),
        Page::Sampler => card(ui, "Sampler", |ui| {
            super::sampler_extra::sampler_settings(app, ui)
        }),
        Page::Record => card(ui, "Aufnahme", |ui| record_tab(app, ui)),
        Page::Streaming => card(ui, "Streaming", |ui| {
            super::broadcast_ui::streaming_tab(app, ui)
        }),
        Page::Sync => card(ui, "Link & MIDI-Clock", |ui| {
            super::sync_ui::sync_tab(app, ui)
        }),
        Page::System => {
            card(ui, "MCP-Server", |ui| mcp_tab(app, ui, ctx));
            card(ui, "Komponenten", |ui| {
                super::components_tab::components_tab(app, ui)
            });
        }
    }
    app.settings.focus = None;
}

const BUFFER_SIZES: [u32; 7] = [64, 128, 256, 512, 1024, 2048, 4096];

/// Show the settings window if open.
pub fn settings_window(app: &mut CrateDeckApp, ctx: &egui::Context) {
    if !app.settings.open {
        return;
    }
    let mut open = true;
    let sc = ctx.screen_rect().size();
    let win_size = egui::vec2(
        (sc.x - 40.0).clamp(400.0, 980.0),
        (sc.y - 80.0).clamp(300.0, 700.0),
    );
    egui::Window::new(tr("Einstellungen"))
        .id(egui::Id::new("settings_window"))
        .open(&mut open)
        .default_size(win_size)
        .min_size([720.0_f32.min(win_size.x), 480.0_f32.min(win_size.y)])
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_min_size(ui.available_size());
            egui::SidePanel::left("settings_side")
                .resizable(false)
                .exact_width(220.0)
                .show_inside(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.settings.search)
                            .hint_text(tr("Einstellung suchen …"))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if !app.settings.search.trim().is_empty() {
                            let hits = search(&app.settings.search);
                            if hits.is_empty() {
                                ui.label(
                                    RichText::new(tr("Nichts gefunden")).color(theme::TEXT_DIM),
                                );
                            }
                            for h in hits {
                                let t = format!("{} › {}", tr(h.page.title()), tr(h.title));
                                if ui.selectable_label(false, t).clicked() {
                                    app.settings.page = h.page;
                                    app.settings.focus = Some(h.section);
                                    app.settings.search.clear();
                                }
                            }
                            return;
                        }
                        let mut last = "";
                        for p in Page::ALL {
                            if p.group() != last {
                                last = p.group();
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(tr(last))
                                        .strong()
                                        .size(12.0)
                                        .color(theme::LABEL),
                                );
                            }
                            if ui
                                .selectable_label(app.settings.page == p, tr(p.title()))
                                .clicked()
                            {
                                app.settings.page = p;
                            }
                        }
                    });
                });
            egui::CentralPanel::default().show_inside(ui, |ui| {
                ui.heading(tr(app.settings.page.title()));
                ui.separator();
                let avail_w = ui.available_width();
                let out = egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let left = ui.min_rect().min.x;
                        page_content(app, ui, ctx);
                        // Content must stay inside the window (the card
                        // frames used to be wider than their space).
                        ui.min_rect().max.x - left
                    });
                let over = out.inner - avail_w;
                let warned_id = egui::Id::new("settings_overflow_warned");
                if over > 1.0
                    && ctx.cumulative_pass_nr() > 10
                    && ui.data(|d| d.get_temp::<Page>(warned_id)) != Some(app.settings.page)
                {
                    ui.data_mut(|d| d.insert_temp(warned_id, app.settings.page));
                    tracing::warn!(
                        "Einstellungen {:?}: Inhalt {over:.0} px zu breit",
                        app.settings.page
                    );
                }
            });
        });
    if !open {
        app.settings.open = false;
        app.settings.capture = None;
        if !app.demo_mode {
            app.cfg.save();
        }
    }
}

fn audio_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    if app.settings.audio.is_none() {
        app.settings.audio = Some(app.cfg.audio.clone());
    }
    let mut pending: AudioConfig = app.settings.audio.clone().unwrap_or_default();
    if app.settings.devices_host.as_ref() != Some(&pending.host) {
        app.settings.devices = output::list_devices(pending.host.as_deref());
        app.settings.devices_host = Some(pending.host.clone());
    }
    if let Some(o) = app.engine.output() {
        let m = &app.engine.shared.master;
        ui.label(
            RichText::new(tf!(
                "Aktiv: {} / {} – {} Hz, {} Kanäle, Puffer {} Frames ({:.1} ms), Dropouts: {}",
                "Active: {} / {} – {} Hz, {} channels, buffer {} frames ({:.1} ms), dropouts: {}",
                o.host,
                crate::i18n::tr_str(&o.device),
                o.sample_rate,
                o.channels,
                m.block_frames.get(),
                m.block_frames.get() as f32 * 1000.0 / o.sample_rate.max(1) as f32,
                m.xruns.get()
            ))
            .color(if o.is_null() { theme::CUE } else { theme::PLAY }),
        );
    }
    if let Some(e) = &app.engine.last_error {
        ui.label(RichText::new(tf!("Fehler: {e}", "Error: {e}")).color(theme::RED));
    }
    ui.add_space(6.0);
    egui::Grid::new("audio_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label(tr("Treiber"));
            let hosts = output::list_hosts();
            egui::ComboBox::from_id_salt("host")
                .width(260.0)
                .selected_text(
                    pending
                        .host
                        .clone()
                        .unwrap_or_else(|| tr("Standard").into()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(pending.host.is_none(), tr("Standard"))
                        .clicked()
                    {
                        pending.host = None;
                        pending.device = None;
                    }
                    for h in hosts {
                        if ui
                            .selectable_label(pending.host.as_deref() == Some(h.as_str()), &h)
                            .clicked()
                        {
                            pending.host = Some(h);
                            pending.device = None;
                        }
                    }
                });
            ui.end_row();

            ui.label(tr("Gerät"));
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("device")
                    .width(260.0)
                    .selected_text(
                        pending
                            .device
                            .clone()
                            .unwrap_or_else(|| tr("Standardgerät").into()),
                    )
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(pending.device.is_none(), tr("Standardgerät"))
                            .clicked()
                        {
                            pending.device = None;
                        }
                        for d in &app.settings.devices {
                            let label = if d.is_default {
                                tf!("{} (Standard)", "{} (default)", d.name)
                            } else {
                                d.name.clone()
                            };
                            if ui
                                .selectable_label(
                                    pending.device.as_deref() == Some(d.name.as_str()),
                                    label,
                                )
                                .clicked()
                            {
                                pending.device = Some(d.name.clone());
                            }
                        }
                    });
                if ui
                    .button("↻")
                    .on_hover_text(tr("Geräteliste aktualisieren"))
                    .clicked()
                {
                    app.settings.devices_host = None;
                }
            });
            ui.end_row();

            let dev = app
                .settings
                .devices
                .iter()
                .find(|d| Some(&d.name) == pending.device.as_ref())
                .or_else(|| app.settings.devices.iter().find(|d| d.is_default))
                .cloned();
            ui.label(tr("Samplerate"));
            let rates = dev
                .as_ref()
                .map(|d| d.sample_rates.clone())
                .unwrap_or_else(|| vec![44_100, 48_000]);
            egui::ComboBox::from_id_salt("rate")
                .selected_text(
                    pending
                        .sample_rate
                        .map(|r| format!("{r} Hz"))
                        .unwrap_or_else(|| tr("Gerätestandard").into()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(pending.sample_rate.is_none(), tr("Gerätestandard"))
                        .clicked()
                    {
                        pending.sample_rate = None;
                    }
                    for r in rates {
                        if ui
                            .selectable_label(pending.sample_rate == Some(r), format!("{r} Hz"))
                            .clicked()
                        {
                            pending.sample_rate = Some(r);
                        }
                    }
                });
            ui.end_row();

            ui.label(tr("Puffergröße"));
            let rate = pending
                .sample_rate
                .or(dev.as_ref().map(|d| d.default_rate))
                .unwrap_or(48_000);
            let lat = |b: u32| b as f32 * 1000.0 / rate as f32;
            egui::ComboBox::from_id_salt("buffer")
                .selected_text(match pending.buffer_frames {
                    Some(b) => tf!("{b} Frames ({:.1} ms)", "{b} frames ({:.1} ms)", lat(b)),
                    None => tr("Treiberstandard").into(),
                })
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(pending.buffer_frames.is_none(), tr("Treiberstandard"))
                        .clicked()
                    {
                        pending.buffer_frames = None;
                    }
                    for b in BUFFER_SIZES {
                        let ok = dev
                            .as_ref()
                            .and_then(|d| d.buffer_range)
                            .is_none_or(|(min, max)| b >= min && b <= max);
                        let label = tf!(
                            "{b} Frames ({:.1} ms){}",
                            "{b} frames ({:.1} ms){}",
                            lat(b),
                            if ok {
                                ""
                            } else {
                                tr(" – evtl. nicht unterstützt")
                            }
                        );
                        if ui
                            .selectable_label(pending.buffer_frames == Some(b), label)
                            .clicked()
                        {
                            pending.buffer_frames = Some(b);
                        }
                    }
                });
            ui.end_row();

            let max_ch = dev.as_ref().map(|d| d.max_channels).unwrap_or(2) as u32;
            let pair_label = |c: u32| tf!("Kanal {}/{}", "Channel {}/{}", c + 1, c + 2);
            ui.label(tr("Master-Ausgang"));
            egui::ComboBox::from_id_salt("master_ch")
                .selected_text(pair_label(pending.master_channel))
                .show_ui(ui, |ui| {
                    let mut c = 0;
                    while c + 1 < max_ch.max(2) {
                        if ui
                            .selectable_label(pending.master_channel == c, pair_label(c))
                            .clicked()
                        {
                            pending.master_channel = c;
                        }
                        c += 2;
                    }
                });
            ui.end_row();

            ui.label(tr("Kopfhörer-Ausgang"));
            egui::ComboBox::from_id_salt("cue_ch")
                .selected_text(
                    pending
                        .cue_channel
                        .map(pair_label)
                        .unwrap_or_else(|| tr("keiner").into()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(pending.cue_channel.is_none(), tr("keiner"))
                        .clicked()
                    {
                        pending.cue_channel = None;
                    }
                    let mut c = 0;
                    while c + 1 < max_ch {
                        if c != pending.master_channel
                            && ui
                                .selectable_label(pending.cue_channel == Some(c), pair_label(c))
                                .clicked()
                        {
                            pending.cue_channel = Some(c);
                        }
                        c += 2;
                    }
                });
            ui.end_row();

            ui.label("");
            ui.checkbox(
                &mut pending.cue_split,
                tr("Split-Modus für Stereo-Geräte (links Kopfhörer mono, rechts Master mono)"),
            );
            ui.end_row();
        });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .button(RichText::new(tr("Übernehmen")).strong())
            .clicked()
        {
            app.cfg.audio = pending.clone();
            let r = app.engine.restart(&app.cfg.audio, app.demo_mode);
            app.reload_decks_after_restart(ctx);
            match r {
                Ok(()) => app.set_status(tr("Audioeinstellungen übernommen"), false),
                Err(e) => app.set_status(
                    tf!(
                        "Audiogerät konnte nicht geöffnet werden: {e}",
                        "Audio device could not be opened: {e}"
                    ),
                    true,
                ),
            }
            if !app.demo_mode {
                app.cfg.save();
            }
        }
        if ui.button(tr("Zurücksetzen")).clicked() {
            pending = app.cfg.audio.clone();
        }
    });
    ui.add_space(8.0);
    ui.label(RichText::new(tr("Tipp: Kleinere Puffer senken die Latenz (Ziel < 10 ms). Treten Dropouts auf, Puffer vergrößern.")).color(theme::TEXT_DIM));
    if cfg!(target_os = "windows") && !output::list_hosts().iter().any(|h| h == "ASIO") {
        ui.label(
            RichText::new(tr(
                "ASIO ist in diesem Build nicht aktiviert – siehe README (Feature „asio“).",
            ))
            .color(theme::TEXT_DIM),
        );
    }
    ui.add_space(6.0);
    ui.checkbox(
        &mut pending.no_device,
        tr("Kein Audiogerät verwenden (z. B. nur Netzwerk)"),
    )
    .on_hover_text(tr("Die Engine läuft auf einem Zeitgeber – nützlich auf einem Rechner ohne passenden Ausgang. Wird mit „Übernehmen“ aktiv."));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("Netzwerk-Lautsprecher und Senden → Streaming"))
                .color(super::theme::TEXT_DIM),
        );
        if ui.button(tr("Zu Streaming")).clicked() {
            app.settings.page = Page::Streaming;
            app.settings.focus = Some("speakers");
        }
    });
    app.settings.audio = Some(pending);
}

fn midi_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    if app.settings.midi_ports.is_empty() {
        app.settings.midi_ports = app.midi.ports.inputs.clone();
    }
    super::midi_ui::controller_section(app, ui, ctx);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(tr("Controller:"));
        let current = app.midi.conn.as_ref().map(|c| c.name.clone());
        egui::ComboBox::from_id_salt("midi_port")
            .width(280.0)
            .selected_text(
                current
                    .clone()
                    .unwrap_or_else(|| tr("nicht verbunden").into()),
            )
            .show_ui(ui, |ui| {
                for p in app.settings.midi_ports.clone() {
                    if ui
                        .selectable_label(current.as_deref() == Some(p.as_str()), &p)
                        .clicked()
                    {
                        app.connect_midi(&p, ctx);
                    }
                }
            });
        if ui
            .button("↻")
            .on_hover_text(tr("Ports neu suchen"))
            .clicked()
        {
            app.settings.midi_ports = midi::list_inputs();
        }
        if app.midi.conn.is_some() && ui.button(tr("Trennen")).clicked() {
            app.disconnect_midi();
            app.cfg.midi_device = None;
        }
    });
    if app.settings.midi_ports.is_empty() {
        ui.label(RichText::new(tr("Keine MIDI-Eingänge gefunden.")).color(theme::TEXT_DIM));
    }
    let last = app.midi.last.lock().ok().and_then(|l| l.clone());
    ui.label(
        RichText::new(tf!(
            "Zuletzt empfangen: {}",
            "Last received: {}",
            last.unwrap_or_else(|| "—".into())
        ))
        .color(theme::TEXT_DIM),
    );
    let learning = app.midi.learn.lock().ok().and_then(|l| l.clone());
    if let Some((t, _)) = &learning {
        ui.label(
            RichText::new(tf!(
                "MIDI-Learn aktiv für „{t}“ – jetzt Regler/Taste am Controller bewegen …",
                "MIDI learn active for “{t}” – now move a control on the controller …"
            ))
            .color(theme::CUE)
            .strong(),
        );
    }
    ui.horizontal(|ui| {
        if ui
            .button(tr("Standard-Mapping laden"))
            .on_hover_text(tr("Generisches 2-Deck-Layout als Ausgangspunkt"))
            .clicked()
        {
            app.set_mapping(
                midi::Mapping::generic_two_deck(),
                crate::controller::Origin::Learn,
            );
        }
        if ui.button(tr("Mapping speichern")).clicked() {
            app.save_mapping();
        }
        if ui.button(tr("Mapping laden …")).clicked() {
            if let Some(f) = rfd::FileDialog::new()
                .add_filter(tr("MIDI-Mapping"), &["toml"])
                .pick_file()
            {
                match midi::Mapping::load(&f) {
                    Ok(m) => {
                        app.set_mapping(m, crate::controller::Origin::User(f.clone()));
                        app.set_status(tr("MIDI-Mapping geladen"), false);
                    }
                    Err(e) => app.set_status(format!("MIDI-Mapping: {e}"), true),
                }
            }
        }
        if ui.button(tr("Exportieren …")).clicked() {
            if let Some(f) = rfd::FileDialog::new()
                .set_file_name("mapping.toml")
                .save_file()
            {
                if let Ok(m) = app.midi.mapping.lock() {
                    let _ = m.save(&f);
                }
            }
        }
    });
    ui.separator();
    jog_settings(app, ui);
    ui.separator();
    let mut targets: Vec<(String, String, midi::ControlMode)> = Action::all()
        .into_iter()
        .map(|a| (a.id(), a.label(), midi::ControlMode::Button))
        .collect();
    for (id, label) in continuous_targets() {
        let mode = if id.ends_with(".jog") {
            midi::ControlMode::Relative
        } else {
            midi::ControlMode::Absolute
        };
        targets.push((id, label, mode));
    }
    let mapping = app
        .midi
        .mapping
        .lock()
        .map(|m| m.clone())
        .unwrap_or_default();
    egui::Grid::new("midi_grid")
        .striped(true)
        .num_columns(3)
        .show(ui, |ui| {
            for (id, label, mode) in targets {
                ui.label(label);
                let b = mapping
                    .binding_for(&id)
                    .map(|b| b.key.to_string())
                    .unwrap_or_else(|| "—".into());
                ui.label(RichText::new(b).monospace().color(theme::CUE));
                ui.horizontal(|ui| {
                    // Relative encoders: how the controller codes its steps.
                    if mode == midi::ControlMode::Relative {
                        if let Some(enc) = mapping.binding_for(&id).map(|b| b.encoding) {
                            let mut e = enc;
                            egui::ComboBox::from_id_salt(("enc", &id))
                                .width(150.0)
                                .selected_text(encoding_label(e))
                                .show_ui(ui, |ui| {
                                    for x in midi::RelEncoding::ALL {
                                        ui.selectable_value(&mut e, x, encoding_label(x));
                                    }
                                });
                            if e != enc {
                                if let Ok(mut m) = app.midi.mapping.lock() {
                                    m.set_encoding(&id, e);
                                }
                                app.mapping_changed();
                            }
                        }
                    }
                    let is_learning = learning.as_ref().is_some_and(|(t, _)| t == &id);
                    if ui.selectable_label(is_learning, tr("Lernen")).clicked() {
                        if let Ok(mut l) = app.midi.learn.lock() {
                            *l = if is_learning {
                                None
                            } else {
                                Some((id.clone(), mode))
                            };
                        }
                    }
                    if ui
                        .small_button("✕")
                        .on_hover_text(tr("Zuordnung löschen"))
                        .clicked()
                    {
                        if let Ok(mut m) = app.midi.mapping.lock() {
                            m.forget(&id);
                        }
                        app.mapping_changed();
                    }
                });
                ui.end_row();
            }
        });
    super::hid_ui::section(app, ui);
}

/// Mixer: EQ model of all channels (applies at once, without a click).
fn eq_model_settings(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    use core_audio::dsp::EqModel;
    ui.label(RichText::new(tr("Mixer: EQ-Modell")).strong());
    let cur = EqModel::from_u32(app.engine.shared.mixer.eq_model.get());
    for (m, name, hint) in [
        (
            EqModel::Isolator,
            tr("Isolator"),
            tr("Drei Bänder mit steilen Weichen, linker Anschlag = Band ganz weg (+6 dB rechts)"),
        ),
        (
            EqModel::Classic,
            tr("Klassischer DJ-Mixer-EQ"),
            tr("Kuhschwanz/Glocke wie an Club-Mixern: +6 dB bis −26 dB, sanftere Kurven"),
        ),
        (
            EqModel::TwoBand,
            tr("2 Bänder"),
            tr("Nur Bass und Höhen (+6 dB bis −26 dB), der Mitten-Regler hat keine Wirkung"),
        ),
    ] {
        ui.horizontal(|ui| {
            if ui.radio(cur == m, name).clicked() && cur != m {
                app.set_eq_model(m);
            }
            ui.label(RichText::new(hint).size(11.0).color(theme::TEXT_DIM));
        });
    }
    ui.label(
        RichText::new(tr(
            "Gilt für alle Kanäle und wirkt sofort. Die Kill-Tasten (K) schalten in jedem Modell das Band ganz ab.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
}

/// Name of a jog step coding.
fn encoding_label(e: midi::RelEncoding) -> &'static str {
    match e {
        midi::RelEncoding::TwosComplement => tr("Zweierkomplement (1 / 127)"),
        midi::RelEncoding::Offset64 => tr("64 ± n (65 / 63)"),
        midi::RelEncoding::SignBit => tr("Vorzeichen-Bit (1 / 65)"),
    }
}

/// Jog wheel: resolution, scratch sensitivity, mouse scratch.
fn jog_settings(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(RichText::new(tr("Jogwheel und Scratchen")).strong());
    let mut jog = app.midi.mapping.lock().map(|m| m.jog).unwrap_or_default();
    let before = jog;
    egui::Grid::new("jog_grid")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label(tr("Schritte pro Umdrehung"));
            ui.add(
                egui::DragValue::new(&mut jog.ticks_per_rev)
                    .range(16.0..=16_384.0)
                    .speed(4.0),
            )
            .on_hover_text(tr(
                "Wie viele Impulse der Controller bei einer ganzen Umdrehung sendet (siehe Handbuch, oft 128 … 2048)",
            ));
            ui.end_row();
            ui.label(tr("Eine Umdrehung = Sekunden Audio"));
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut jog.secs_per_rev)
                        .range(0.2..=10.0)
                        .speed(0.02)
                        .fixed_decimals(2),
                );
                if ui
                    .small_button(tr("33⅓ U/min"))
                    .on_hover_text(tr("Wie eine Schallplatte: 1,8 s pro Umdrehung"))
                    .clicked()
                {
                    jog.secs_per_rev = 1.8;
                }
            });
            ui.end_row();
        });
    if jog != before {
        if let Ok(mut m) = app.midi.mapping.lock() {
            m.jog = jog;
        }
        app.ctl.state.jog_secs_per_tick.set(jog.secs_per_tick());
    }
    ui.label(
        RichText::new(tr(
            "„Jog berühren“ (Note) schaltet auf Scratch, „Jog drehen“ (relativer Regler) bewegt dann die Platte; ohne Berührung ist Drehen Pitch Bend.",
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    if ui
        .checkbox(
            &mut app.cfg.mouse_scratch,
            tr("Mit der Maus scratchen: große Waveform eines laufenden Decks gedrückt halten und ziehen"),
        )
        .changed()
        && !app.demo_mode
    {
        app.cfg.save();
    }
}

fn keys_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tr(
            "Auf „Ändern“ klicken und die neue Taste drücken (Esc bricht ab).",
        ))
        .color(theme::TEXT_DIM),
    );
    if ui.button(tr("Standard wiederherstellen")).clicked() {
        app.cfg.shortcuts = default_shortcuts();
        app.rebuild_keymap();
    }
    ui.separator();
    egui::Grid::new("keys_grid")
        .striped(true)
        .num_columns(3)
        .show(ui, |ui| {
            for a in Action::all() {
                let id = a.id();
                ui.label(a.label());
                let k = app
                    .cfg
                    .shortcuts
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| "—".into());
                let capturing = app.settings.capture.as_deref() == Some(id.as_str());
                ui.label(
                    RichText::new(if capturing {
                        tr("Taste drücken …").to_string()
                    } else {
                        k
                    })
                    .monospace()
                    .color(theme::CUE),
                );
                ui.horizontal(|ui| {
                    if ui.button(tr("Ändern")).clicked() {
                        app.settings.capture = Some(id.clone());
                    }
                    if ui
                        .small_button("✕")
                        .on_hover_text(tr("Kürzel entfernen"))
                        .clicked()
                    {
                        app.cfg.shortcuts.remove(&id);
                        app.rebuild_keymap();
                    }
                });
                ui.end_row();
            }
        });
}

fn library_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.label(RichText::new(tr("Unterstützte Importformate")).strong());
    super::formats_info(ui);
    ui.separator();
    ui.label(RichText::new(tr("Importierte Ordner")).strong());
    if app.library.folders.is_empty() {
        ui.label(RichText::new(tr("noch keine")).color(theme::TEXT_DIM));
    }
    for f in app.library.folders.clone() {
        ui.label(f.display().to_string());
    }
    ui.horizontal(|ui| {
        if ui.button(tr("Ordner hinzufügen …")).clicked() {
            super::import_folder_dialog(app, ctx);
        }
        if ui.button(tr("Rekordbox-XML / Traktor-NML …")).clicked() {
            super::import_external_dialog(app, ctx);
        }
        if ui.button(tr("Demo-Tracks erzeugen")).clicked() {
            super::create_demo_tracks(app, ctx);
        }
    });
    if ui
        .checkbox(
            &mut app.cfg.watch_folders,
            tr("Ordner auf neue Dateien überwachen"),
        )
        .changed()
    {
        app.restart_watcher(ctx);
    }
    ui.separator();
    ui.label(RichText::new(tr("Analyse")).strong());
    ui.checkbox(
        &mut app.cfg.phrase_cues,
        tr("Hot Cues an Phrasengrenzen setzen (nur leere Slots)"),
    )
    .on_hover_text(tr(
        "Die Analyse erkennt Intro, Aufbau, Drop, Break und Outro und legt Hot Cues an deren Anfang – belegte Slots werden nie überschrieben",
    ));
    ui.horizontal(|ui| {
        ui.label(tr("BPM-Bereich:"));
        for (min, label) in [
            (68.0, "68–136"),
            (75.0, "75–150"),
            (88.0, "88–176"),
            (100.0, "100–200"),
        ] {
            if ui
                .selectable_label((app.cfg.bpm_min - min).abs() < 0.1, label)
                .clicked()
            {
                app.cfg.bpm_min = min;
            }
        }
    });
    ui.horizontal(|ui| {
        if ui
            .button(tr("Nicht analysierte Tracks analysieren"))
            .clicked()
        {
            app.queue_unanalyzed(ctx);
        }
        if ui.button(tr("Alle neu analysieren")).clicked() {
            app.reanalyze_all(ctx);
        }
    });
    ui.label(
        RichText::new(tf!("Ausstehend: {}", "Pending: {}", app.analyzer.pending))
            .color(theme::TEXT_DIM),
    );
    library_storage(app, ui);
}

fn decks_settings(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(tr("Standard-Pitchbereich:"));
        for (r, l) in [(0.08f32, "±8 %"), (0.16, "±16 %"), (0.5, "±50 %")] {
            if ui
                .selectable_label((app.cfg.pitch_range - r).abs() < 1e-4, l)
                .clicked()
            {
                app.cfg.pitch_range = r;
                for deck in &app.engine.shared.decks {
                    deck.pitch_range.set(r);
                }
            }
        }
    });
    ui.checkbox(&mut app.cfg.keylock_default, tr("Keylock standardmäßig an"));
    ui.checkbox(
        &mut app.cfg.reset_key_on_load,
        tr("Key Shift beim Laden zurücksetzen"),
    );
    ui.horizontal(|ui| {
        ui.label(tr("Key Sync passt an:"));
        ui.radio_value(
            &mut app.cfg.key_sync_target,
            analysis::KeySyncTarget::Harmonic,
            tr("harmonisch (gleich, Nachbar oder Paralleltonart)"),
        );
        ui.radio_value(
            &mut app.cfg.key_sync_target,
            analysis::KeySyncTarget::Same,
            tr("gleiche Tonart"),
        );
    });
    if ui
        .checkbox(
            &mut app.cfg.keylock_hq,
            tr("Keylock in hoher Qualität (Signalsmith Stretch)"),
        )
        .on_hover_text(tr(
            "Aus: einfacher, sparsamer Pitch-Shifter (gut bis etwa ±8 %)",
        ))
        .changed()
    {
        app.engine.shared.mixer.keylock_hq.set(app.cfg.keylock_hq);
    }
    ui.horizontal(|ui| {
        ui.checkbox(
            &mut app.cfg.auto_gain,
            tr("Auto-Gain beim Laden (EBU R128), Ziel:"),
        )
        .on_hover_text(tr(
            "Gleicht unterschiedlich laute Tracks über den Gain-Regler an",
        ));
        ui.add_enabled(
            app.cfg.auto_gain,
            egui::Slider::new(&mut app.cfg.auto_gain_target, -18.0..=-6.0).suffix(" LUFS"),
        );
    });
}

fn stems_page(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.checkbox(
        &mut app.cfg.auto_stems,
        tr("Stems (Vocals, Drums, Bass, Melodie) nach dem Laden automatisch trennen"),
    )
    .on_hover_text(tr(
        "Läuft im Hintergrund, benötigt etwa das 1,5-Fache des Track-Speichers zusätzlich",
    ));
    stems_settings(app, ui);
}

/// Where the library is, its backups and "restore a backup".
fn library_storage(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.separator();
    ui.label(RichText::new(tr("Bibliothek und Sicherungen")).strong());
    let db = app
        .library
        .storage_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| tr("(nicht auf der Festplatte)").to_string());
    ui.label(
        RichText::new(tf!(
            "Datenbank (SQLite): {db} – {} Tracks",
            "Database (SQLite): {db} – {} tracks",
            app.library.len()
        ))
        .color(theme::TEXT_DIM),
    );
    ui.label(
        RichText::new(tf!(
            "Täglich beim Start eine Sicherung nach {} (die letzten 5 bleiben).",
            "Once a day at start a backup to {} (the last 5 are kept).",
            crate::library_io::backups_dir().display()
        ))
        .size(11.0)
        .color(theme::TEXT_DIM),
    );
    ui.collapsing(tr("Sicherung wiederherstellen …"), |ui| {
        let list = library::backup::list_backups(&crate::library_io::backups_dir());
        if list.is_empty() {
            ui.label(RichText::new(tr("Noch keine Sicherungen")).color(theme::TEXT_DIM));
        }
        for b in list {
            ui.horizontal(|ui| {
                let tracks = b
                    .tracks
                    .map(|n| tf!("{n} Tracks", "{n} tracks"))
                    .unwrap_or_else(|| tr("nicht lesbar").to_string());
                let what = if b.before_restore {
                    tr("vor Wiederherstellung")
                } else {
                    tr("täglich")
                };
                ui.label(format!("{}  ·  {tracks}  ·  {what}", b.label));
                if ui
                    .add_enabled(
                        b.tracks.is_some(),
                        egui::Button::new(tr("Wiederherstellen …")),
                    )
                    .clicked()
                {
                    app.lib_io.confirm_restore = Some(b.path.clone());
                }
            });
        }
    });
}

fn record_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(tr("Format:"));
        for (f, l) in [
            (RecordFormat::Wav, "WAV (24 Bit)"),
            (RecordFormat::Flac, "FLAC (24 Bit)"),
        ] {
            if ui.selectable_label(app.cfg.record_format == f, l).clicked() {
                app.cfg.record_format = f;
            }
        }
    });
    let dir = app
        .cfg
        .record_dir
        .clone()
        .unwrap_or_else(config::default_record_dir);
    ui.horizontal(|ui| {
        ui.label(tf!("Ordner: {}", "Folder: {}", dir.display()));
        if ui.button(tr("Ändern …")).clicked() {
            if let Some(d) = rfd::FileDialog::new().set_directory(&dir).pick_folder() {
                app.cfg.record_dir = Some(d);
            }
        }
    });
    let info = app.engine.recorder().info();
    if let Some(c) = info.current {
        ui.label(
            RichText::new(tf!("Aufnahme läuft: {}", "Recording: {}", c.display()))
                .color(theme::RED),
        );
    }
    if let Some(l) = info.last_file {
        ui.label(tf!(
            "Letzte Aufnahme: {}",
            "Last recording: {}",
            l.display()
        ));
    }
    if let Some(e) = info.error {
        ui.label(RichText::new(tf!("Fehler: {e}", "Error: {e}")).color(theme::RED));
    }
    let label = if app.engine.recorder().is_recording() {
        tr("Aufnahme stoppen")
    } else {
        tr("Aufnahme starten")
    };
    if ui.button(label).clicked() {
        app.toggle_recording();
    }
}

fn mcp_tab(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.label(
        RichText::new(tr(
            "Der MCP-Server erlaubt KI-Assistenten (z. B. Claude), CrateDeck zu bedienen: \
             Bibliothek durchsuchen, Tracks laden, Play/Sync/Hot Cues/Loops, Mixer, Effekte, \
             Aufnahme und harmonisch passende Tracks vorschlagen. Er ist nur auf diesem \
             Rechner erreichbar (127.0.0.1).",
        ))
        .color(theme::TEXT_DIM),
    );
    ui.add_space(6.0);
    let mut changed = false;
    changed |= ui
        .checkbox(&mut app.cfg.mcp_enabled, tr("MCP-Server aktivieren"))
        .changed();
    ui.horizontal(|ui| {
        ui.label(tr("Port:"));
        let mut port = app.cfg.mcp_port as u32;
        if ui
            .add(egui::DragValue::new(&mut port).range(1024..=65535))
            .changed()
        {
            app.cfg.mcp_port = port as u16;
        }
        if ui.button(tr("Übernehmen")).clicked() {
            changed = true;
        }
    });
    if changed {
        app.restart_mcp(ctx);
        if !app.demo_mode {
            app.cfg.save();
        }
    }
    match (&app.mcp, &app.mcp_error) {
        (Some(s), _) => {
            ui.label(
                RichText::new(tf!(
                    "● Läuft: http://127.0.0.1:{}/mcp",
                    "● Running: http://127.0.0.1:{}/mcp",
                    s.port
                ))
                .color(theme::PLAY),
            );
        }
        (None, Some(e)) => {
            ui.label(RichText::new(tf!("Fehler: {e}", "Error: {e}")).color(theme::RED));
        }
        _ => {
            ui.label(RichText::new(tr("Aus")).color(theme::TEXT_DIM));
        }
    }
    ui.separator();
    let port = app.cfg.mcp_port;
    let url = format!("http://127.0.0.1:{port}/mcp");
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| config::APP_ID.into());
    ui.label(RichText::new(tr("Einrichtung")).strong());
    ui.label(tr("Claude Code (Terminal):"));
    let cmd = format!("claude mcp add --transport http {} {url}", config::APP_ID);
    copy_row(ui, &cmd);
    ui.label(tr("Andere Clients mit HTTP-Unterstützung: Adresse"));
    copy_row(ui, &url);
    ui.label(tr("Clients, die ein Programm starten (z. B. Claude Desktop) – Eintrag in der MCP-Konfiguration:"));
    let json = format!(
        "{{\n  \"mcpServers\": {{\n    \"{id}\": {{\n      \"command\": {},\n      \"args\": [\"--mcp-stdio\", \"--port\", \"{port}\"]\n    }}\n  }}\n}}",
        serde_json::to_string(&exe).unwrap_or_default(),
        id = config::APP_ID
    );
    copy_row(ui, &json);
    ui.label(
        RichText::new(tf!(
            "{} muss dabei laufen und der Server aktiviert sein.",
            "{} must be running with the server enabled.",
            config::APP_NAME
        ))
        .color(theme::TEXT_DIM),
    );
}

/// Copyable code box that follows the window width without making the
/// window grow: the button is laid out first (right-to-left), then the text
/// box takes exactly the remaining width – never more than is available.
fn copy_row(ui: &mut egui::Ui, text: &str) {
    let rows = text.lines().count().max(1);
    let height = rows as f32 * 18.0 + 8.0;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.button(tr("Kopieren")).clicked() {
                ui.ctx().copy_text(text.to_string());
            }
            let mut t = text.to_string();
            ui.add(
                egui::TextEdit::multiline(&mut t)
                    .code_editor()
                    .desired_rows(rows)
                    .desired_width(ui.available_width().max(120.0)),
            );
        },
    );
}

fn stems_settings(app: &mut CrateDeckApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tr(
            "KI-Modelle für die Stem-Trennung: siehe Reiter „Komponenten“.",
        ))
        .color(theme::TEXT_DIM),
    );
    ui.checkbox(
        &mut app.cfg.save_stems,
        tr("Getrennte Stems speichern (beim nächsten Laden sofort da)"),
    );
    ui.checkbox(
        &mut app.cfg.reset_stems_on_load,
        tr("Stem-Regler beim Laden zurücksetzen"),
    )
    .on_hover_text(tr(
        "Lautstärke 100 % und Filter aus für jeden neu geladenen Track",
    ));
    ui.horizontal(|ui| {
        if ui
            .button(tr("Stems für die ganze Sammlung vorberechnen"))
            .on_hover_text(tr("Läuft nacheinander im Hintergrund, Track für Track"))
            .clicked()
        {
            let tracks: Vec<library::Track> = app
                .library
                .tracks()
                .iter()
                .filter(|t| !t.stems_cached)
                .cloned()
                .collect();
            app.set_status(
                tf!(
                    "Stems für {} Tracks werden berechnet",
                    "Computing stems for {} tracks",
                    tracks.len()
                ),
                false,
            );
            app.stem_batch.queue(tracks, app.stem_model());
        }
        if app.stem_batch.pending() > 0 && ui.button(tr("Abbrechen")).clicked() {
            app.stem_batch.cancel();
        }
    });
    let cached = app
        .library
        .tracks()
        .iter()
        .filter(|t| t.stems_cached)
        .count();
    ui.label(
        RichText::new(tf!(
            "Gespeicherte Stems: {cached} Tracks, {:.1} GB in {}",
            "Saved stems: {cached} tracks, {:.1} GB in {}",
            crate::stems_cache::size_bytes() as f64 / 1e9,
            crate::stems_cache::root().display()
        ))
        .color(theme::TEXT_DIM),
    );
}

#[cfg(test)]
mod index_tests {
    use super::*;

    #[test]
    fn sections_are_unique_per_page() {
        for (i, a) in INDEX.iter().enumerate() {
            for b in &INDEX[i + 1..] {
                assert!(
                    !(a.page == b.page && a.section == b.section),
                    "duplicate section {}",
                    a.section
                );
            }
        }
    }

    #[test]
    fn every_page_has_a_section() {
        for p in Page::ALL {
            assert!(INDEX.iter().any(|e| e.page == p), "{p:?} has no entry");
        }
    }

    #[test]
    fn search_finds_the_right_page() {
        let page = |q: &str| search(q).first().map(|e| e.page);
        assert_eq!(page("Puffer"), Some(Page::AudioOut));
        assert_eq!(page("Mikrofon").map(|_| ()), Some(()));
        assert!(search("Mikrofon").iter().any(|e| e.page == Page::Mixer));
        assert!(search("Mikrofon").iter().any(|e| e.page == Page::Inputs));
        assert_eq!(page("Sandbox"), Some(Page::Decks));
        assert_eq!(page("Link"), Some(Page::Sync));
        assert_eq!(page("Sonos"), Some(Page::Streaming));
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// A card (frame with margin and border) must never be wider than the
    /// space it is given, at any window width and UI zoom.
    #[test]
    fn cards_stay_inside_their_space() {
        for zoom in [1.0f32, 1.25, 1.5] {
            for width in [720.0f32, 980.0, 1500.0] {
                let ctx = egui::Context::default();
                ctx.set_zoom_factor(zoom);
                #[allow(clippy::field_reassign_with_default)]
                let mut raw = egui::RawInput::default();
                raw.screen_rect = Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 800.0),
                ));
                let mut worst = 0.0f32;
                let _ = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let avail = ui.available_width();
                        let before = ui.min_rect().min.x;
                        card(ui, "Test", |ui| {
                            form(ui, "t", |ui| {
                                row(ui, "Sprache", |ui| {
                                    ui.label("x");
                                });
                            });
                        });
                        worst = worst.max(ui.min_rect().max.x - before - avail);
                    });
                });
                assert!(worst <= 0.5, "card {worst} px too wide at {width}/{zoom}");
            }
        }
    }

    /// The sidebar groups are named once each, in one block.
    #[test]
    fn sidebar_groups_are_contiguous_and_unique() {
        let mut seen: Vec<&str> = Vec::new();
        for p in Page::ALL {
            if seen.last() != Some(&p.group()) {
                assert!(!seen.contains(&p.group()), "group {} twice", p.group());
                seen.push(p.group());
            }
        }
    }
}
