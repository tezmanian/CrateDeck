//! Device detection from port names. Systems name the same device
//! differently:
//!
//! * Windows: `DJControl Starlight`, sometimes `2- DJControl Starlight` or
//!   `MIDIIN2 (DJControl Starlight)` for a second port,
//! * macOS: `DJControl Starlight`,
//! * Linux (ALSA): `DJControl Starlight:DJControl Starlight MIDI 1 20:0`.
//!
//! A mapping lists patterns; a pattern matches when it is contained in the
//! port name, ignoring case and punctuation.

/// Lower case, every run of non-alphanumeric characters becomes one space.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    out.trim_end().to_string()
}

/// Does `port` match one of the patterns?
pub fn matches(patterns: &[String], port: &str) -> bool {
    let p = normalize(port);
    patterns
        .iter()
        .map(|x| normalize(x))
        .any(|x| !x.is_empty() && p.contains(&x))
}

/// The device part of a port name (without system decorations such as
/// `MIDIIN2 (…)`, `2- …`, the ALSA client part and port numbers).
pub fn base_name(port: &str) -> String {
    let mut s = port.trim();
    // Linux: "Client:Port Name 20:0" – the client name is the device.
    if let Some((client, _)) = s.split_once(':') {
        if !client.trim().is_empty() {
            s = client.trim();
        }
    }
    // Windows: "MIDIIN2 (Name)" / "MIDIOUT2 (Name)".
    if let (Some(a), Some(b)) = (s.find('('), s.rfind(')')) {
        let head = s[..a].trim().to_ascii_uppercase();
        if head.starts_with("MIDIIN") || head.starts_with("MIDIOUT") {
            s = &s[a + 1..b];
        }
    }
    let mut n = normalize(s);
    // Windows numbering "2 name" and trailing " midi 1", " 0".
    if let Some((first, rest)) = n.split_once(' ') {
        if first.chars().all(|c| c.is_ascii_digit()) {
            n = rest.to_string();
        }
    }
    for suffix in [" midi 1", " midi", " 0", " 1"] {
        if let Some(x) = n.strip_suffix(suffix) {
            n = x.to_string();
        }
    }
    n
}

/// The output port that belongs to the input `input`: the same name,
/// otherwise the same device name.
pub fn find_output(input: &str, outputs: &[String]) -> Option<String> {
    if let Some(o) = outputs.iter().find(|o| o.as_str() == input) {
        return Some(o.clone());
    }
    let want = base_name(input);
    if want.is_empty() {
        return None;
    }
    outputs
        .iter()
        .find(|o| base_name(o) == want)
        .cloned()
        .or_else(|| {
            outputs
                .iter()
                .find(|o| {
                    let b = base_name(o);
                    !b.is_empty() && (b.contains(&want) || want.contains(&b))
                })
                .cloned()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starlight_port_names_on_every_system() {
        let p = vec!["DJControl Starlight".to_string()];
        for port in [
            "DJControl Starlight",
            "2- DJControl Starlight",
            "MIDIIN2 (DJControl Starlight)",
            "DJControl Starlight:DJControl Starlight MIDI 1 20:0",
            "djcontrol starlight",
            "DJControl_Starlight",
        ] {
            assert!(matches(&p, port), "{port}");
        }
        assert!(!matches(&p, "DJControl Inpulse 200"));
        assert!(!matches(&[String::new()], "anything"), "empty pattern");
    }

    #[test]
    fn output_found_for_the_input() {
        let outs: Vec<String> = [
            "Microsoft GS Wavetable Synth",
            "MIDIOUT2 (DJControl Starlight)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            find_output("DJControl Starlight", &outs).as_deref(),
            Some("MIDIOUT2 (DJControl Starlight)")
        );
        let linux = vec!["DJControl Starlight:DJControl Starlight MIDI 1 24:0".to_string()];
        assert_eq!(
            find_output(
                "DJControl Starlight:DJControl Starlight MIDI 1 24:0",
                &linux
            )
            .as_deref(),
            Some(linux[0].as_str())
        );
        assert_eq!(base_name("2- DJControl Starlight"), "djcontrol starlight");
        assert!(find_output("Some Keyboard", &outs).is_none());
    }
}
