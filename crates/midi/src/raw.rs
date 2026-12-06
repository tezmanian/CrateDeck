//! Raw messages a mapping sends by itself: when the controller connects
//! (`on_connect`), when it is let go (`on_disconnect`) and at intervals
//! (`keep_alive`, also SysEx). Written as hex text in the mapping, e.g.
//! `"B0 7F 7F"` or `"F0 00 40 05 00 00 02 06 00 03 4E F7"`.

use serde::{Deserialize, Serialize};

/// What the user chose for the lighting a device has on its own (the base
/// of the Starlight): its own light show, the level of the deck, or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BaseLight {
    /// The device's own light show.
    #[default]
    Device,
    /// CrateDeck shows the level of the deck.
    Level,
    /// Dark.
    Off,
}

impl BaseLight {
    /// All choices in display order.
    pub const ALL: [BaseLight; 3] = [BaseLight::Device, BaseLight::Level, BaseLight::Off];
}

/// A message sent as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawMessage {
    /// Bytes as hex, separated by spaces.
    pub data: String,
    /// Only sent while the base lighting is one of these (empty = always).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub light: Vec<BaseLight>,
}

impl RawMessage {
    /// A message that is always sent.
    pub fn new(data: &str) -> Self {
        Self {
            data: data.to_string(),
            light: Vec::new(),
        }
    }

    /// The bytes (`None` if the text is not a valid MIDI message).
    pub fn bytes(&self) -> Option<Vec<u8>> {
        parse_hex(&self.data)
    }

    /// Is it sent with this base lighting?
    pub fn applies(&self, light: BaseLight) -> bool {
        self.light.is_empty() || self.light.contains(&light)
    }
}

/// A message repeated at intervals so the device keeps working.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeepAlive {
    /// Bytes as hex.
    pub data: String,
    /// Seconds between two messages.
    pub every_secs: f64,
}

impl KeepAlive {
    /// The bytes (`None` if invalid).
    pub fn bytes(&self) -> Option<Vec<u8>> {
        parse_hex(&self.data)
    }
}

/// Parse "B0 7F 7F" (also without spaces, `0x` prefixes allowed) into a
/// complete MIDI message: a channel message with its data bytes, or a SysEx
/// from `F0` to `F7`.
pub fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for tok in text.split_whitespace() {
        let tok = tok.trim_start_matches("0x").trim_start_matches("0X");
        if tok.is_empty() || tok.len() > 2 || !tok.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(tok, 16).ok()?);
    }
    let status = *bytes.first()?;
    let ok = match status {
        0xF0 => {
            bytes.last() == Some(&0xF7)
                && bytes.len() >= 2
                && bytes[1..bytes.len() - 1].iter().all(|b| *b < 0x80)
        }
        0x80..=0xBF | 0xE0..=0xEF => bytes.len() == 3 && bytes[1..].iter().all(|b| *b < 0x80),
        0xC0..=0xDF => bytes.len() == 2 && bytes[1] < 0x80,
        _ => false,
    };
    ok.then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_messages_and_sysex() {
        assert_eq!(parse_hex("B0 7F 7F"), Some(vec![0xB0, 0x7F, 0x7F]));
        assert_eq!(parse_hex("90 24 00"), Some(vec![0x90, 0x24, 0x00]));
        assert_eq!(parse_hex("c0 05"), Some(vec![0xC0, 0x05]));
        assert_eq!(
            parse_hex("F0 00 40 05 F7"),
            Some(vec![0xF0, 0x00, 0x40, 0x05, 0xF7])
        );
        assert_eq!(parse_hex("0x90 0x24 0x7F"), Some(vec![0x90, 0x24, 0x7F]));
    }

    #[test]
    fn invalid_text_is_refused() {
        for bad in [
            "",
            "B0 7F",
            "B0 7F 80",
            "XY 00 00",
            "F0 00 40",
            "F0 80 F7",
            "7F 00 00",
            "B0 7F 7F 00",
            "90 24 000",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn messages_depend_on_the_base_lighting() {
        let mut m = RawMessage::new("90 24 00");
        assert!(m.applies(BaseLight::Device), "always without a list");
        m.light = vec![BaseLight::Level, BaseLight::Off];
        assert!(!m.applies(BaseLight::Device));
        assert!(m.applies(BaseLight::Level) && m.applies(BaseLight::Off));
    }
}
