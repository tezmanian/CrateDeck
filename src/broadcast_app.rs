//! Broadcasting from the app: start/stop ON AIR, passwords, the title of
//! the track that is heard, connection tests.

use std::collections::HashMap;
use std::time::Instant;

use core_audio::dsp::{channel_fader_gain, crossfader_gains};
use core_audio::params::XfaderAssign;
use core_audio::NUM_DECKS;
use crossbeam_channel::Receiver;

use crate::app::CrateDeckApp;
use crate::broadcast::leading::{DeckLevel, LeadTracker};
use crate::broadcast::profiles;
use crate::broadcast::protocol::{format_title, Refusal};
use crate::broadcast::sender::{self, Broadcast, Reason, State};
use crate::i18n::tr;

/// State of broadcasting (GUI side).
#[derive(Default)]
pub struct BroadcastState {
    /// The running broadcast.
    pub running: Option<Broadcast>,
    /// Profile name of the running broadcast.
    pub profile: String,
    /// Passwords typed this session (not saved anywhere else).
    pub passwords: HashMap<String, String>,
    /// Profile waiting for its password (dialog).
    pub ask: Option<(String, String)>,
    /// Connection test running.
    pub test: Option<Receiver<Result<(), Reason>>>,
    /// Result of the last test (text, is error).
    pub test_result: Option<(String, bool)>,
    /// Which track is heard.
    pub lead: LeadTracker,
    last_check: Option<Instant>,
    sent_title: String,
    automix_deck: Option<usize>,
    started: Option<Instant>,
    /// The broadcast started the recorder.
    recording: bool,
}

/// A readable reason.
pub fn reason_text(r: &Reason) -> String {
    match r {
        Reason::Refused(Refusal::Auth) => tr("Passwort oder Benutzer falsch").into(),
        Reason::Refused(Refusal::MountInUse) => {
            tr("Mountpoint ist belegt (eine andere Quelle sendet dort)").into()
        }
        Reason::Refused(Refusal::Format) => tr("Der Server unterstützt das Format nicht").into(),
        Reason::Refused(Refusal::TooMany) => tr("Der Server hat zu viele Quellen").into(),
        Reason::Refused(Refusal::Other(s)) => {
            tf!("Server-Antwort: {s}", "Server answer: {s}")
        }
        Reason::Network(e) => tf!("Netzwerk: {e}", "Network: {e}"),
    }
}

/// Short status text of a broadcast.
pub fn state_text(s: &State) -> String {
    match s {
        State::Stopped => tr("aus").into(),
        State::Connecting => tr("verbindet …").into(),
        State::OnAir(since) => {
            let d = crate::ui::widgets::format_duration(since.elapsed().as_secs_f64());
            tf!("auf Sendung {d}", "on air {d}")
        }
        State::Retrying { at, .. } => {
            let n = at.saturating_duration_since(Instant::now()).as_secs() + 1;
            tf!(
                "Verbindung getrennt – neuer Versuch in {n} s",
                "Connection lost – next try in {n} s"
            )
        }
        State::Failed(r) => tf!("Fehler: {}", "Error: {}", reason_text(r)),
    }
}

impl CrateDeckApp {
    /// The password of a profile: typed this session or from the keyring.
    pub fn broadcast_password(&self, profile: &str) -> Option<String> {
        self.broadcast
            .passwords
            .get(profile)
            .cloned()
            .or_else(|| profiles::load_password(profile))
    }

    /// Start ON AIR with the selected profile (asks for the password if
    /// none is known). Returns false with a status message if it cannot.
    pub fn start_broadcast(&mut self) -> bool {
        if self.broadcast.running.is_some() {
            return true;
        }
        let Some(p) = self.cfg.broadcast.current().cloned() else {
            self.set_status(
                tr("Noch kein Server – in Einstellungen → Streaming anlegen"),
                true,
            );
            self.settings.open = true;
            self.settings.page = crate::ui::settings::Page::Streaming;
            self.settings.focus = Some("broadcast");
            return false;
        };
        let Some(password) = self.broadcast_password(&p.name) else {
            self.broadcast.ask = Some((p.name.clone(), String::new()));
            return false;
        };
        let b = Broadcast::start(p.target(&password), self.engine.tap());
        self.broadcast.lead = LeadTracker::default();
        self.broadcast.sent_title.clear();
        self.broadcast.last_check = None;
        self.broadcast.running = Some(b);
        self.broadcast.profile = p.name.clone();
        self.broadcast.started = Some(Instant::now());
        self.broadcast.recording = false;
        if self.cfg.broadcast.also_record && !self.engine.recorder().is_recording() {
            self.toggle_recording();
            self.broadcast.recording = true;
        }
        self.set_status(
            tf!("Sende an „{}“ …", "Broadcasting to “{}” …", p.name),
            false,
        );
        true
    }

    /// For screenshots: a receiver on this machine that accepts and drops
    /// the stream, so ON AIR is real without any server.
    pub fn start_demo_broadcast(&mut self) {
        use std::io::{Read, Write};
        let Ok(l) = std::net::TcpListener::bind("127.0.0.1:0") else {
            return;
        };
        let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                while matches!(s.read(&mut buf), Ok(n) if n > 0) {}
            }
        });
        let p = crate::broadcast::profiles::Profile {
            name: "Demo".into(),
            host: "127.0.0.1".into(),
            port,
            ..Default::default()
        };
        self.broadcast
            .passwords
            .insert(p.name.clone(), "demo".into());
        self.cfg.broadcast.profiles = vec![p];
        self.cfg.broadcast.selected = 0;
        self.start_broadcast();
    }

    /// Stop broadcasting.
    pub fn stop_broadcast(&mut self) {
        let Some(b) = self.broadcast.running.take() else {
            return;
        };
        b.stop();
        // Closing the connection happens in the background.
        std::thread::spawn(move || b.finish());
        if self.broadcast.recording && self.engine.recorder().is_recording() {
            self.toggle_recording();
        }
        self.broadcast.recording = false;
        self.set_status(tr("Sendung beendet"), false);
    }

    /// The decks as the master hears them.
    fn deck_levels(&self) -> [Option<DeckLevel>; NUM_DECKS] {
        // What the audience hears: the real master, also during the sandbox.
        let sh = self.master_sh();
        let (xa, xb) = crossfader_gains(sh.mixer.crossfader.get(), sh.mixer.xfader_curve.get());
        let master = sh.mixer.master_volume.get();
        std::array::from_fn(|d| {
            let id = self.master_loaded(d)?.id;
            let p = &sh.decks[d];
            let xf = match XfaderAssign::from_u32(p.xfader_assign.get()) {
                XfaderAssign::A => xa,
                XfaderAssign::B => xb,
                XfaderAssign::Thru => 1.0,
            };
            let peak = self.master_deck_meter[d][0].max(self.master_deck_meter[d][1]);
            Some(DeckLevel {
                track: id,
                playing: sh.deck_status[d].playing.get(),
                level: peak * channel_fader_gain(p.fader.get()) * xf * p.auto_vol.get() * master,
            })
        })
    }

    /// Which track is heard on the master (10 s stable; Automix at once).
    /// `lead` and `automix_deck` belong to the caller (broadcast, network speakers).
    pub fn lead_update(
        &self,
        lead: &mut LeadTracker,
        automix_deck: &mut Option<usize>,
        secs: f64,
    ) -> Option<u64> {
        let mut changed = lead.update(secs, &self.deck_levels());
        let am = self.automix.current;
        if am != *automix_deck {
            *automix_deck = am;
            if let Some(t) = am.and_then(|d| self.master_loaded(d).map(|l| l.id)) {
                changed = lead.force(t).or(changed);
            }
        }
        changed
    }

    /// Per frame: connection test results and the metadata title.
    pub fn broadcast_tick(&mut self) {
        if let Some(rx) = &self.broadcast.test {
            if let Ok(r) = rx.try_recv() {
                self.broadcast.test = None;
                self.broadcast.test_result = Some(match r {
                    Ok(()) => (tr("Verbindung klappt").to_string(), false),
                    Err(e) => (reason_text(&e), true),
                });
            }
        }
        // The titles follow the real master, also while the sandbox is on.
        if self.broadcast.running.is_none() {
            return;
        }
        let now = Instant::now();
        if self
            .broadcast
            .last_check
            .is_some_and(|t| now.duration_since(t).as_millis() < 250)
        {
            return;
        }
        self.broadcast.last_check = Some(now);
        let secs = self
            .broadcast
            .started
            .map(|s| s.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let mut lead = std::mem::take(&mut self.broadcast.lead);
        let mut am = self.broadcast.automix_deck;
        let changed = self.lead_update(&mut lead, &mut am, secs);
        self.broadcast.lead = lead;
        self.broadcast.automix_deck = am;
        if changed.is_none() {
            return;
        }
        let Some(track) = self.broadcast.lead.current() else {
            return;
        };
        let text = (0..NUM_DECKS)
            .filter_map(|d| self.master_loaded(d))
            .find(|l| l.id == track)
            .map(|l| format_title(&self.cfg.broadcast.title_pattern, &l.artist, &l.title));
        if let Some(text) = text.filter(|t| *t != self.broadcast.sent_title) {
            let at = self.engine.tap().frames();
            if let Some(b) = &self.broadcast.running {
                b.set_title(at, text.clone());
            }
            self.broadcast.sent_title = text;
        }
    }

    /// Check the server of a profile in the background.
    pub fn test_broadcast(&mut self, profile: usize) {
        let Some(p) = self.cfg.broadcast.profiles.get(profile).cloned() else {
            return;
        };
        let Some(password) = self.broadcast_password(&p.name) else {
            self.broadcast.test_result =
                Some((tr("Bitte zuerst ein Passwort eingeben").to_string(), true));
            return;
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.broadcast.test = Some(rx);
        self.broadcast.test_result = None;
        let t = p.target(&password);
        std::thread::spawn(move || {
            let _ = tx.send(sender::test_connection(&t));
        });
    }

    /// The title currently sent.
    pub fn broadcast_title(&self) -> &str {
        &self.broadcast.sent_title
    }

    /// Use a typed password: for this session, and save it in the keyring
    /// when there is one.
    pub fn set_broadcast_password(&mut self, profile: &str, password: &str) {
        if password.is_empty() {
            return;
        }
        self.broadcast
            .passwords
            .insert(profile.to_string(), password.to_string());
        if let Err(e) = profiles::save_password(profile, password) {
            tracing::warn!("Passwort nicht im Schlüsselbund gespeichert: {e}");
            self.set_status(
                tr("Kein Schlüsselbund – das Passwort gilt nur bis zum Beenden"),
                true,
            );
        }
    }
}
