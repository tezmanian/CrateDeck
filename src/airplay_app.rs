//! AirPlay in the app: finding speakers, choosing them, starting the
//! output from the master tap, volume per speaker, the delay shown on
//! screen, track information on the speakers.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use airplay::discovery::Discovery;
use airplay::{DeviceInfo, DeviceSpec, DeviceState, Output, OutputConfig, Support};
use core_audio::tap::Subscription;
use serde::{Deserialize, Serialize};

use crate::app::CrateDeckApp;
use crate::broadcast::leading::LeadTracker;
use crate::i18n::tr;

/// Where the master goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    /// The sound card plays the master too.
    #[default]
    Extra,
    /// Only AirPlay: the sound card gets just the headphones.
    Only,
}

/// Settings (saved).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AirplayConfig {
    /// Chosen speakers (ids).
    pub selected: Vec<String>,
    /// Names of chosen speakers (to show them while they are not found).
    pub names: HashMap<String, String>,
    /// Volume per speaker 0..1.
    pub volumes: HashMap<String, f32>,
    /// Also or only.
    pub mode: Mode,
    /// Target latency in seconds.
    pub latency_secs: f64,
}

impl Default for AirplayConfig {
    fn default() -> Self {
        Self {
            selected: Vec::new(),
            names: HashMap::new(),
            volumes: HashMap::new(),
            mode: Mode::Extra,
            latency_secs: 2.0,
        }
    }
}

/// Master tap as the source of the AirPlay output.
struct TapSource(Subscription);

impl airplay::PcmSource for TapSource {
    fn recv(&mut self, wait: Duration) -> Option<airplay::PcmBlock> {
        self.0.recv(wait).map(|b| airplay::PcmBlock {
            rate: b.rate,
            samples: b.samples.to_vec(),
        })
    }

    fn queued_frames(&self) -> usize {
        self.0.queued_frames()
    }
}

/// State of AirPlay (GUI side).
#[derive(Default)]
pub struct AirplayState {
    discovery: Option<Discovery>,
    discovery_failed: bool,
    /// Speakers found (refreshed about once a second).
    pub devices: Vec<DeviceInfo>,
    checked: Option<Instant>,
    /// The running output.
    pub output: Option<Output>,
    /// Latency the output was started with.
    started_latency: f64,
    /// Passwords typed this session.
    pub passwords: HashMap<String, String>,
    /// Speaker waiting for its password (dialog): (id, typed).
    pub ask: Option<(String, String)>,
    /// Which track is heard (for the information on the speakers).
    lead: LeadTracker,
    automix_deck: Option<usize>,
    sent_title: String,
    last_states: HashMap<String, bool>,
    started: Option<Instant>,
}

/// Text of a speaker's state.
pub fn state_text(s: &DeviceState) -> String {
    match s {
        DeviceState::Connecting => tr("verbindet …").into(),
        DeviceState::Playing => tr("verbunden").into(),
        DeviceState::Retrying { secs, reason } => tf!(
            "getrennt ({}) – neuer Versuch in {secs} s",
            "lost ({}) – next try in {secs} s",
            error_text(reason)
        ),
        DeviceState::Failed(e) => tf!("Fehler: {}", "Error: {}", error_text(e)),
    }
}

fn error_text(e: &airplay::Error) -> String {
    match e {
        airplay::Error::Password => tr("Passwort fehlt oder ist falsch").into(),
        airplay::Error::Busy => tr("Lautsprecher ist belegt").into(),
        airplay::Error::Refused(s) => tf!("abgelehnt: {s}", "refused: {s}"),
        other => other.to_string(),
    }
}

/// How a speaker shows in the list.
pub fn support_text(s: Support) -> Option<&'static str> {
    match s {
        Support::Yes => None,
        Support::AirPlay2Only => Some(tr("nicht unterstützt (nur AirPlay 2)")),
        Support::NoCodec => Some(tr("nicht unterstützt (Format)")),
    }
}

impl CrateDeckApp {
    /// Settings changed: apply at the next opportunity.
    pub fn airplay_refresh(&mut self) {
        self.airplay.checked = None;
    }

    /// Per frame: refresh the list, start/stop the output, send titles.
    pub fn airplay_tick(&mut self) {
        if self.demo_mode {
            return;
        }
        let wanted = !self.cfg.airplay.selected.is_empty();
        // Discovery runs while the settings are open or speakers are chosen.
        if (wanted || self.settings.open)
            && self.airplay.discovery.is_none()
            && !self.airplay.discovery_failed
        {
            match Discovery::start() {
                Ok(d) => self.airplay.discovery = Some(d),
                Err(e) => {
                    tracing::warn!("AirPlay-Suche nicht möglich: {e}");
                    self.airplay.discovery_failed = true;
                }
            }
        }
        let due = self
            .airplay
            .checked
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(800));
        if due {
            self.airplay.checked = Some(Instant::now());
            if let Some(d) = &self.airplay.discovery {
                self.airplay.devices = d.devices();
            }
            self.airplay_sync();
        }
        self.airplay_title();
    }

    /// The speakers to play to right now: chosen, found and usable.
    fn airplay_specs(&self) -> Vec<DeviceSpec> {
        self.airplay
            .devices
            .iter()
            .filter(|d| self.cfg.airplay.selected.contains(&d.id) && d.support() == Support::Yes)
            .map(|d| DeviceSpec {
                info: d.clone(),
                password: d.password.then(|| self.airplay_password(&d.id)).flatten(),
                volume: self.cfg.airplay.volumes.get(&d.id).copied().unwrap_or(0.5),
            })
            .collect()
    }

    /// The password of a speaker: typed this session or from the keyring.
    pub fn airplay_password(&self, id: &str) -> Option<String> {
        self.airplay
            .passwords
            .get(id)
            .cloned()
            .or_else(|| crate::broadcast::profiles::load_password(&format!("airplay-{id}")))
    }

    /// Remember a typed password (keyring when there is one).
    pub fn set_airplay_password(&mut self, id: &str, password: &str) {
        if password.is_empty() {
            return;
        }
        self.airplay
            .passwords
            .insert(id.to_string(), password.to_string());
        if crate::broadcast::profiles::save_password(&format!("airplay-{id}"), password).is_err() {
            self.set_status(
                tr("Kein Schlüsselbund – das Passwort gilt nur bis zum Beenden"),
                true,
            );
        }
        self.airplay.checked = None;
    }

    /// Start, update or stop the output to match the settings.
    fn airplay_sync(&mut self) {
        let mut specs = self.airplay_specs();
        // Speakers that need a password we do not have yet: ask once.
        if let Some(d) = specs
            .iter()
            .find(|s| s.info.password && s.password.is_none())
            .map(|s| s.info.id.clone())
        {
            if self.airplay.ask.is_none() {
                self.airplay.ask = Some((d.clone(), String::new()));
            }
            specs.retain(|s| s.info.id != d);
        }
        let any = !self.cfg.airplay.selected.is_empty();
        if !any {
            if self.airplay.output.take().is_some() {
                self.engine.shared.mixer.master_mute.set(false);
            }
            return;
        }
        if self.airplay.output.is_some()
            && (self.airplay.started_latency - self.cfg.airplay.latency_secs).abs() > 1e-9
        {
            // A new latency applies to new sessions: restart the output.
            self.airplay.output = None;
        }
        if self.airplay.output.is_none() {
            let sub = self.engine.tap().subscribe(48_000 * 3);
            self.airplay.output = Some(Output::start(
                Box::new(TapSource(sub)),
                OutputConfig {
                    latency_secs: self.cfg.airplay.latency_secs,
                    receiver_key: None,
                },
            ));
            self.airplay.started_latency = self.cfg.airplay.latency_secs;
            self.airplay.started = Some(Instant::now());
            self.airplay.lead = LeadTracker::default();
            self.airplay.sent_title.clear();
        }
        let only = self.cfg.airplay.mode == Mode::Only;
        self.engine.shared.mixer.master_mute.set(only);
        if let Some(o) = &self.airplay.output {
            o.set_devices(specs);
            // Tell the user when a speaker drops out or returns.
            let status = o.status();
            let mut report = Vec::new();
            for st in &status {
                let ok = st.state == DeviceState::Playing;
                if let Some(was) = self.airplay.last_states.insert(st.id.clone(), ok) {
                    if was && !ok {
                        report.push((st.name.clone(), false));
                    } else if !was && ok {
                        report.push((st.name.clone(), true));
                    }
                }
            }
            for (name, back) in report {
                self.set_status(
                    if back {
                        tf!(
                            "AirPlay: „{name}“ wieder verbunden",
                            "AirPlay: “{name}” connected again"
                        )
                    } else {
                        tf!(
                            "AirPlay: „{name}“ getrennt – es wird weiter versucht",
                            "AirPlay: “{name}” lost – still trying"
                        )
                    },
                    !back,
                );
            }
        }
    }

    /// Track information on the speakers when a track starts being heard.
    fn airplay_title(&mut self) {
        if self.airplay.output.is_none() || self.sandbox_on() {
            return;
        }
        let secs = self
            .airplay
            .started
            .map(|s| s.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let mut lead = std::mem::take(&mut self.airplay.lead);
        let mut am = self.airplay.automix_deck;
        let changed = self.lead_update(&mut lead, &mut am, secs);
        self.airplay.lead = lead;
        self.airplay.automix_deck = am;
        if changed.is_none() {
            return;
        }
        let Some(track) = self.airplay.lead.current() else {
            return;
        };
        let t = self
            .decks
            .iter()
            .filter_map(|d| d.loaded.as_ref())
            .find(|l| l.id == track)
            .map(|l| (l.title.clone(), l.artist.clone()));
        if let (Some((title, artist)), Some(o)) = (t, &self.airplay.output) {
            let key = format!("{artist}\u{1}{title}");
            if key != self.airplay.sent_title {
                o.send_metadata(&title, &artist, "");
                self.airplay.sent_title = key;
            }
        }
    }

    /// "AirPlay: 2 Lautsprecher · ca. 1,8 s Verzögerung" for the top bar.
    pub fn airplay_summary(&self) -> Option<String> {
        let o = self.airplay.output.as_ref()?;
        let playing = o
            .status()
            .iter()
            .filter(|s| s.state == DeviceState::Playing)
            .count();
        let delay = o.delay_secs();
        Some(if playing == 0 {
            tr("AirPlay: verbindet …").to_string()
        } else {
            tf!(
                "AirPlay: {playing} Lautsprecher · ca. {delay:.1} s Verzögerung",
                "AirPlay: {playing} speaker(s) · about {delay:.1} s delay"
            )
        })
    }

    /// Speakers for MCP: found ones with their state.
    pub fn airplay_list(&self) -> Vec<serde_json::Value> {
        let status = self
            .airplay
            .output
            .as_ref()
            .map(|o| o.status())
            .unwrap_or_default();
        self.airplay
            .devices
            .iter()
            .map(|d| {
                let st = status.iter().find(|s| s.id == d.id);
                serde_json::json!({
                    "id": d.id,
                    "name": d.name,
                    "model": d.model,
                    "address": d.host.to_string(),
                    "supported": d.support() == Support::Yes,
                    "support": format!("{:?}", d.support()),
                    "password_required": d.password,
                    "selected": self.cfg.airplay.selected.contains(&d.id),
                    "volume": self.cfg.airplay.volumes.get(&d.id),
                    "state": st.map(|s| state_text(&s.state)),
                })
            })
            .collect()
    }
}
