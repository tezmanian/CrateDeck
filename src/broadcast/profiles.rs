//! Saved server profiles (in the config file) and their passwords (in the
//! system keyring only – never in a file).

use serde::{Deserialize, Serialize};

use super::encode::Format;
use super::protocol::{Server, StreamInfo};
use super::sender::Target;

/// One saved server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Name of the profile (also the keyring entry).
    pub name: String,
    /// Server kind.
    pub server: Server,
    /// Host.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Icecast mountpoint.
    pub mount: String,
    /// User.
    pub user: String,
    /// Icecast over HTTPS.
    pub tls: bool,
    /// Format.
    pub format: Format,
    /// kbit/s.
    pub kbps: u32,
    /// Sample rate (MP3: 44100 or 48000).
    pub rate: u32,
    /// Station name.
    pub stream_name: String,
    /// Description.
    pub description: String,
    /// Genre.
    pub genre: String,
    /// Station web page.
    pub url: String,
    /// List publicly.
    pub public: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Icecast".into(),
            server: Server::Icecast,
            host: "localhost".into(),
            port: 8000,
            mount: "/live".into(),
            user: "source".into(),
            tls: false,
            format: Format::Opus,
            kbps: 128,
            rate: 48_000,
            stream_name: "CrateDeck".into(),
            description: String::new(),
            genre: String::new(),
            url: String::new(),
            public: false,
        }
    }
}

impl Profile {
    /// What the sender needs; limits applied.
    pub fn target(&self, password: &str) -> Target {
        let (kbps, rate) = self.format.clamp(self.kbps, self.rate);
        Target {
            server: self.server,
            host: self.host.trim().to_string(),
            port: self.port,
            mount: self.mount.clone(),
            user: self.user.clone(),
            password: password.to_string(),
            tls: self.tls && self.server == Server::Icecast,
            format: self.format,
            kbps,
            rate,
            info: StreamInfo {
                name: self.stream_name.clone(),
                description: self.description.clone(),
                genre: self.genre.clone(),
                url: self.url.clone(),
                public: self.public,
                kbps,
            },
        }
    }
}

/// Settings of broadcasting.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BroadcastConfig {
    /// Saved servers.
    pub profiles: Vec<Profile>,
    /// The one ON AIR uses.
    pub selected: usize,
    /// Record while broadcasting.
    pub also_record: bool,
    /// Title pattern, `{artist}` and `{title}`.
    pub title_pattern: String,
}

impl Default for BroadcastConfig {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            selected: 0,
            also_record: false,
            title_pattern: "{artist} – {title}".into(),
        }
    }
}

impl BroadcastConfig {
    /// The selected profile.
    pub fn current(&self) -> Option<&Profile> {
        self.profiles
            .get(self.selected)
            .or_else(|| self.profiles.first())
    }
}

const SERVICE: &str = "CrateDeck broadcast";

/// Save a password in the system keyring. `Err` if there is none to use.
pub fn save_password(profile: &str, password: &str) -> Result<(), String> {
    keyring::Entry::new(SERVICE, profile)
        .and_then(|e| e.set_password(password))
        .map_err(|e| e.to_string())
}

/// The saved password, if the keyring has one.
pub fn load_password(profile: &str) -> Option<String> {
    keyring::Entry::new(SERVICE, profile)
        .and_then(|e| e.get_password())
        .ok()
}

/// Forget a saved password.
pub fn delete_password(profile: &str) {
    if let Ok(e) = keyring::Entry::new(SERVICE, profile) {
        let _ = e.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_never_hold_passwords_and_are_clamped() {
        let c = BroadcastConfig {
            profiles: vec![Profile {
                server: Server::Shoutcast,
                tls: true,
                format: Format::Mp3,
                kbps: 64,
                rate: 22_050,
                ..Default::default()
            }],
            selected: 9,
            ..Default::default()
        };
        let text = toml::to_string(&c).unwrap();
        assert!(!text.to_lowercase().contains("password"));
        let t = c.current().unwrap().target("secret");
        assert_eq!((t.kbps, t.rate, t.tls), (128, 44_100, false));
        assert_eq!(t.password, "secret");
        // Old configs without the section load.
        let c: BroadcastConfig = toml::from_str("").unwrap();
        assert!(c.profiles.is_empty());
        assert_eq!(c.title_pattern, "{artist} – {title}");
    }
}
