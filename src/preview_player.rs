//! Library preview player: plays a track on the headphones only (its own
//! engine voice, never on the master). Space or the ▶ in a row starts it at
//! the first hot cue or about 30 % into the track; clicking the small
//! overview jumps. Only a segment around the position is decoded (seeking),
//! so it starts quickly at any place.

use std::time::Instant;

use crossbeam_channel::Receiver;
use eframe::egui;
use library::{Track, TrackId};

use core_audio::preview::PreviewBuffer;
use core_audio::Command;

use crate::app::CrateDeckApp;
use crate::i18n::tr;

/// Seconds decoded per start or jump.
const SEGMENT_SECS: f64 = 90.0;

/// State of the preview player (GUI thread).
#[derive(Default)]
pub struct PreviewPlayer {
    /// Track asked for (playing or being decoded).
    pub track: Option<TrackId>,
    loading: Option<(u64, Receiver<Result<PreviewBuffer, String>>)>,
    seq: u64,
    /// When the last start was asked for (start latency in the log).
    asked: Option<Instant>,
    /// When the last segment went to the engine.
    sent: Option<Instant>,
}

/// Where the preview of a track starts: the earliest hot cue, else about
/// 30 % of the length.
pub fn start_position(t: &Track) -> f64 {
    t.hot_cues
        .iter()
        .flatten()
        .map(|h| h.position)
        .filter(|p| *p >= 0.0)
        .min_by(|a, b| a.total_cmp(b))
        .unwrap_or(t.duration.max(0.0) * 0.3)
}

impl CrateDeckApp {
    /// Preview `id` from `at` seconds (None = start position).
    pub fn preview_start(&mut self, id: TrackId, at: Option<f64>, ctx: &egui::Context) {
        let Some(t) = self.library.get(id).cloned() else {
            return;
        };
        if crate::drives::is_offline(&t.path) {
            let name = self
                .library
                .drive_label_of(&t.path)
                .unwrap_or_else(|| t.path.display().to_string());
            self.set_status(
                tf!(
                    "Vorhören geht gerade nicht: Laufwerk ‚{name}‘ ist nicht verbunden",
                    "Can't preview right now: drive ‘{name}’ is not connected"
                ),
                false,
            );
            return;
        }
        let start = at.unwrap_or_else(|| start_position(&t)).max(0.0);
        let (tx, rx) = crossbeam_channel::bounded(1);
        let p = &mut self.preview;
        p.seq += 1;
        p.track = Some(id);
        p.loading = Some((p.seq, rx));
        p.asked = Some(Instant::now());
        let ctx = ctx.clone();
        let path = t.path.clone();
        let _ = std::thread::Builder::new()
            .name("cratedeck-preview".into())
            .spawn(move || {
                let r = core_audio::track::decode_segment(&path, start, SEGMENT_SECS)
                    .map(|(samples, rate, offset)| PreviewBuffer {
                        track: id,
                        samples,
                        rate,
                        offset_secs: offset,
                    })
                    .map_err(|e| e.to_string());
                let _ = tx.send(r);
                ctx.request_repaint();
            });
    }

    /// Stop the preview.
    pub fn preview_stop(&mut self) {
        self.preview.track = None;
        self.preview.loading = None;
        self.engine.send(Command::PreviewStop);
    }

    /// Start `id`, or stop it if it is the one playing.
    pub fn preview_toggle(&mut self, id: TrackId, ctx: &egui::Context) {
        if self.preview.track == Some(id) {
            self.preview_stop();
        } else {
            self.preview_start(id, None, ctx);
        }
    }

    /// Track playing in the preview and its position (s).
    pub fn preview_now(&self) -> Option<(TrackId, f64)> {
        let st = &self.engine.shared.preview;
        let id = self.preview.track?;
        (st.playing.get() && st.track.get() == id).then(|| (id, st.pos_secs.get()))
    }

    /// Per frame: hand a decoded segment to the engine; notice the end.
    pub fn preview_tick(&mut self) {
        if let Some((seq, rx)) = &self.preview.loading {
            if let Ok(r) = rx.try_recv() {
                let current = *seq == self.preview.seq;
                self.preview.loading = None;
                match r {
                    Ok(buf) if current => {
                        if let Some(t) = self.preview.asked.take() {
                            tracing::debug!("Vorhören startet nach {} ms", t.elapsed().as_millis());
                        }
                        self.engine
                            .send(Command::PreviewPlay(std::sync::Arc::new(buf)));
                        self.preview.sent = Some(Instant::now());
                    }
                    Ok(_) => {}
                    Err(e) => {
                        self.preview.track = None;
                        self.set_status(
                            tf!("Vorhören nicht möglich: {e}", "Can't preview: {e}"),
                            true,
                        );
                    }
                }
            }
            return;
        }
        // Played to the end of the segment.
        let st = &self.engine.shared.preview;
        if self.preview.track.is_some()
            && self
                .preview
                .sent
                .is_some_and(|t| t.elapsed().as_millis() > 300)
            && !st.playing.get()
            && st.track.get() == 0
        {
            self.preview.track = None;
        }
    }
}

/// No headphone output: neither headphone channels nor split mode.
pub fn no_headphones(a: &core_audio::AudioConfig) -> bool {
    a.cue_channel.is_none() && !a.cue_split
}

/// The preview strip of the browser: play/stop, title, a small overview
/// with phrases to jump in, the time.
pub fn strip(app: &mut CrateDeckApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    use crate::ui::theme;
    use egui::{pos2, vec2, Color32, Rect, RichText, Sense, Stroke};
    let target = app.preview.track.or(app.browser.selected);
    let Some(t) = target.and_then(|id| app.library.get(id).cloned()) else {
        return;
    };
    let now = app.preview_now();
    let playing = now.is_some_and(|(id, _)| id == t.id);
    let loading = app.preview.loading.is_some() && app.preview.track == Some(t.id);
    ui.horizontal(|ui| {
        ui.label(RichText::new("🎧").color(theme::CUE))
            .on_hover_text(tr("Vorhören – nur auf dem Kopfhörer"));
        let label = if playing || loading { "■" } else { "▶" };
        if ui
            .small_button(label)
            .on_hover_text(tr("Vorhören starten/stoppen (Leertaste)"))
            .clicked()
        {
            app.preview_toggle(t.id, ctx);
        }
        ui.add_sized(
            vec2(220.0, 18.0),
            egui::Label::new(RichText::new(t.display_name()).size(12.0)).truncate(),
        );
        // The preview only plays on the headphones: without a headphone
        // output it would run silently – say so instead.
        if no_headphones(&app.cfg.audio)
            && ui
                .link(RichText::new(tr("⚠ Kein Kopfhörer-Ausgang eingestellt")).color(theme::CUE))
                .on_hover_text(tr(
                    "Einstellungen → Audio: Kopfhörer-Kanäle oder Split-Modus wählen",
                ))
                .clicked()
        {
            app.settings.open = true;
            app.settings.page = crate::ui::settings::Page::AudioOut;
        }
        // Small overview: peaks if the analysis has them, phrases, vocals.
        let (rect, resp) = ui.allocate_exact_size(vec2(260.0, 18.0), Sense::click());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 3.0, theme::WAVE_BG);
        let dur = t.duration.max(0.001);
        let x_of = |s: f64| rect.left() + rect.width() * (s / dur).clamp(0.0, 1.0) as f32;
        for ph in &t.phrases {
            let c = library::extras::phrase_color(ph.kind);
            let col = Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
            p.rect_filled(
                Rect::from_min_max(
                    pos2(x_of(ph.start), rect.bottom() - 3.0),
                    pos2(x_of(ph.end), rect.bottom()),
                ),
                0.0,
                col.gamma_multiply(0.85),
            );
        }
        if let Some(v) = &t.vocals {
            for (a, b) in v {
                p.rect_filled(
                    Rect::from_min_max(
                        pos2(x_of(*a), rect.top()),
                        pos2(x_of(*b), rect.top() + 2.0),
                    ),
                    0.0,
                    Color32::from_rgb(0xF2, 0x8C, 0xD8).gamma_multiply(0.8),
                );
            }
        }
        if !t.overview.is_empty() {
            let n = t.overview.len() as f32;
            let cy = rect.center().y - 0.5;
            for (i, v) in t.overview.iter().enumerate() {
                let x = rect.left() + rect.width() * (i as f32 + 0.5) / n;
                let h = (*v as f32 / 255.0) * (rect.height() * 0.5 - 3.0);
                p.line_segment(
                    [pos2(x, cy - h), pos2(x, cy + h)],
                    Stroke::new(1.0_f32, theme::TEXT_DIM.gamma_multiply(0.8)),
                );
            }
        } else {
            p.line_segment(
                [
                    pos2(rect.left(), rect.center().y),
                    pos2(rect.right(), rect.center().y),
                ],
                Stroke::new(1.0_f32, theme::TEXT_DIM.gamma_multiply(0.5)),
            );
        }
        let pos = now.filter(|(id, _)| *id == t.id).map(|n| n.1);
        if let Some(s) = pos {
            let x = x_of(s);
            p.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.5_f32, theme::CUE),
            );
        }
        if resp.clicked() {
            if let Some(m) = resp.interact_pointer_pos() {
                let s = ((m.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * dur;
                app.preview_start(t.id, Some(s), ctx);
            }
        }
        resp.on_hover_text(tr("Klicken: an diese Stelle springen"));
        ui.label(
            RichText::new(match pos {
                Some(s) => format!(
                    "{} / {}",
                    crate::ui::widgets::format_time(s),
                    crate::ui::widgets::format_time(t.duration)
                ),
                None => crate::ui::widgets::format_time(t.duration),
            })
            .size(11.5)
            .monospace()
            .color(theme::TEXT_DIM),
        );
        if playing || loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use library::HotCue;

    #[test]
    fn warns_without_headphone_output() {
        let mut a = core_audio::AudioConfig::default();
        assert!(no_headphones(&a));
        a.cue_split = true;
        assert!(!no_headphones(&a));
        a.cue_split = false;
        a.cue_channel = Some(2);
        assert!(!no_headphones(&a));
    }

    #[test]
    fn starts_at_the_first_hot_cue_or_at_thirty_percent() {
        let mut t = Track {
            duration: 300.0,
            ..Default::default()
        };
        assert_eq!(start_position(&t), 90.0);
        t.hot_cues[3] = Some(HotCue {
            position: 64.0,
            color: 0,
            label: String::new(),
        });
        t.hot_cues[5] = Some(HotCue {
            position: 32.0,
            color: 0,
            label: String::new(),
        });
        assert_eq!(start_position(&t), 32.0, "earliest cue");
    }
}
