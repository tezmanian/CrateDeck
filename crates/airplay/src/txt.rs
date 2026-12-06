//! What a speaker says about itself in its `_raop._tcp` DNS-SD record, and
//! what that means for us: does it take AirPlay 1, which codec, encrypted or
//! not, password.

use std::collections::HashMap;
use std::net::Ipv4Addr;

/// Audio codec of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// Uncompressed 16-bit big-endian PCM.
    Pcm,
    /// Apple Lossless (we write the uncompressed frame form).
    Alac,
}

/// Can we play to this device?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// AirPlay 1 (RAOP) works.
    Yes,
    /// Only AirPlay 2 (HomePod and newer Apple TV settings): not supported.
    AirPlay2Only,
    /// Codec we cannot send.
    NoCodec,
}

/// A speaker found on the network.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceInfo {
    /// Stable id (the hardware address from the service name).
    pub id: String,
    /// Name to show.
    pub name: String,
    /// Address.
    pub host: Ipv4Addr,
    /// RTSP port.
    pub port: u16,
    /// Model (`am`).
    pub model: String,
    /// Codecs (`cn`): 0 PCM, 1 ALAC, 2 AAC, 3 AAC-ELD.
    pub codecs: Vec<u8>,
    /// Encryption types (`et`): 0 none, 1 RSA, 3 FairPlay, 4 MFi, 5 FairPlay SAPv2.5.
    pub encryption: Vec<u8>,
    /// Needs a password (`pw`).
    pub password: bool,
    /// Sample rate (`sr`).
    pub sample_rate: u32,
    /// Channels (`ch`).
    pub channels: u8,
    /// Every TXT entry the device announced, as sent (for the network
    /// monitor and bug reports).
    pub raw_txt: Vec<(String, String)>,
}

fn list(v: Option<&String>) -> Vec<u8> {
    v.map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_default()
}

fn flag(v: Option<&String>) -> bool {
    v.is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
}

/// Split `5855CA1AE288@Living Room._raop._tcp.local.` into (id, name).
pub fn split_instance(fullname: &str) -> (String, String) {
    let inst = fullname.split("._raop.").next().unwrap_or(fullname);
    match inst.split_once('@') {
        Some((id, name)) => (id.to_string(), name.to_string()),
        None => (inst.to_string(), inst.to_string()),
    }
}

impl DeviceInfo {
    /// From the service name, address, port and TXT properties.
    pub fn from_txt(
        fullname: &str,
        host: Ipv4Addr,
        port: u16,
        txt: &HashMap<String, String>,
    ) -> Self {
        let (id, name) = split_instance(fullname);
        Self {
            id,
            name,
            host,
            port,
            model: txt.get("am").cloned().unwrap_or_default(),
            codecs: list(txt.get("cn")),
            encryption: list(txt.get("et")),
            password: flag(txt.get("pw")),
            sample_rate: txt.get("sr").and_then(|s| s.parse().ok()).unwrap_or(44_100),
            channels: txt.get("ch").and_then(|s| s.parse().ok()).unwrap_or(2),
            raw_txt: {
                let mut v: Vec<(String, String)> =
                    txt.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                v.sort();
                v
            },
        }
    }

    /// Can we play to it?
    pub fn support(&self) -> Support {
        let rsa = self.encryption.contains(&1);
        let open = self.encryption.is_empty() || self.encryption == [0];
        // Without RSA (1) and not open: 3/4/5 (also next to 0) is how AirPlay 2
        // receivers speak.
        if !rsa && !open {
            return Support::AirPlay2Only;
        }
        if self.codec().is_none() {
            return Support::NoCodec;
        }
        Support::Yes
    }

    /// The codec to send: ALAC if offered (or if the record does not say),
    /// else PCM.
    pub fn codec(&self) -> Option<Codec> {
        if self.codecs.is_empty() || self.codecs.contains(&1) {
            Some(Codec::Alac)
        } else if self.codecs.contains(&0) {
            Some(Codec::Pcm)
        } else {
            None
        }
    }

    /// Wants the audio encrypted (RSA/AES).
    pub fn wants_encryption(&self) -> bool {
        self.encryption.contains(&1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn typical_airplay_1_receivers() {
        // shairport-sync and an AirPort Express.
        let d = DeviceInfo::from_txt(
            "5855CA1AE288@Living Room._raop._tcp.local.",
            Ipv4Addr::new(192, 168, 1, 5),
            5000,
            &props(&[
                ("cn", "0,1"),
                ("et", "0,1"),
                ("pw", "false"),
                ("am", "AirPort10,115"),
                ("sr", "44100"),
                ("ch", "2"),
            ]),
        );
        assert_eq!(
            (d.id.as_str(), d.name.as_str()),
            ("5855CA1AE288", "Living Room")
        );
        assert_eq!(d.support(), Support::Yes);
        assert_eq!(d.codec(), Some(Codec::Alac));
        assert!(d.wants_encryption() && !d.password);
        // PCM only, password protected.
        let d = DeviceInfo::from_txt(
            "AA@Kitchen._raop._tcp.local.",
            Ipv4Addr::LOCALHOST,
            7000,
            &props(&[("cn", "0"), ("et", "0"), ("pw", "true")]),
        );
        assert_eq!(d.support(), Support::Yes);
        assert_eq!(d.codec(), Some(Codec::Pcm));
        assert!(d.password && !d.wants_encryption());
    }

    #[test]
    fn airplay_2_only_and_unusable_devices_are_marked() {
        // HomePod style record.
        let d = DeviceInfo::from_txt(
            "BB@HomePod._raop._tcp.local.",
            Ipv4Addr::LOCALHOST,
            7000,
            &props(&[
                ("cn", "0,1,2,3"),
                ("et", "0,3,5"),
                ("am", "AudioAccessory5,1"),
            ]),
        );
        assert_eq!(d.support(), Support::AirPlay2Only);
        let d = DeviceInfo::from_txt(
            "CC@X._raop._tcp.local.",
            Ipv4Addr::LOCALHOST,
            7000,
            &props(&[("cn", "2"), ("et", "0,1")]),
        );
        assert_eq!(d.support(), Support::NoCodec);
        assert_eq!(
            split_instance("Plain._raop._tcp.local."),
            ("Plain".into(), "Plain".into())
        );
    }
}
