//! Recordings of HID input reports.
//!
//! One line per report: the time in milliseconds since the start, then the
//! bytes of the report in hexadecimal (the report id first for devices with
//! numbered reports, exactly what the script's `incomingData` gets):
//!
//! ```text
//! # CrateDeck HID recording: time_ms  report bytes (hex)
//! # device: 17cc:1710 Traktor Kontrol S2 MK3
//!        0  01 00 00 00 40 …
//!       10  01 00 00 00 40 …
//! ```
//!
//! Lines starting with `#` are comments (the `device:` line is read back).
//! A recording someone made with a real device can be sent in with a bug
//! report and becomes a test.

/// A recording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recording {
    /// `vvvv:pppp name` of the device the recording came from (may be empty).
    pub device: String,
    /// (milliseconds since the start, report bytes).
    pub reports: Vec<(u64, Vec<u8>)>,
}

impl Recording {
    /// The text form.
    pub fn to_text(&self) -> String {
        let mut s = String::from("# CrateDeck HID recording: time_ms  report bytes (hex)\n");
        if !self.device.is_empty() {
            s.push_str(&format!("# device: {}\n", self.device));
        }
        for (t, r) in &self.reports {
            s.push_str(&format!("{t:>8} "));
            for b in r {
                s.push_str(&format!(" {b:02X}"));
            }
            s.push('\n');
        }
        s
    }

    /// Read the text form; lines that do not parse are skipped.
    pub fn parse(text: &str) -> Recording {
        let mut rec = Recording::default();
        for line in text.lines() {
            let l = line.trim();
            if let Some(c) = l.strip_prefix('#') {
                if let Some(d) = c.trim().strip_prefix("device:") {
                    rec.device = d.trim().to_string();
                }
                continue;
            }
            let l = l.split('#').next().unwrap_or("");
            let mut it = l.split_whitespace();
            let Some(t) = it.next().and_then(|t| t.parse::<u64>().ok()) else {
                continue;
            };
            let bytes: Option<Vec<u8>> = it.map(|p| u8::from_str_radix(p, 16).ok()).collect();
            if let Some(b) = bytes {
                rec.reports.push((t, b));
            }
        }
        rec
    }

    /// Length in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        self.reports.last().map(|r| r.0).unwrap_or(0)
    }
}

/// Collects reports with their times while a device is running.
#[derive(Debug)]
pub struct Recorder {
    start: std::time::Instant,
    rec: Recording,
}

impl Recorder {
    /// Start recording; `device` is the `vvvv:pppp name` label.
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            start: std::time::Instant::now(),
            rec: Recording {
                device: device.into(),
                reports: Vec::new(),
            },
        }
    }

    /// Add a report (time taken now). At most 200 000 reports are kept.
    pub fn push(&mut self, report: &[u8]) {
        if self.rec.reports.len() < 200_000 {
            let t = self.start.elapsed().as_millis() as u64;
            self.rec.reports.push((t, report.to_vec()));
        }
    }

    /// What was recorded so far.
    pub fn finish(self) -> Recording {
        self.rec
    }

    /// Number of reports so far.
    pub fn len(&self) -> usize {
        self.rec.reports.len()
    }

    /// Nothing recorded yet?
    pub fn is_empty(&self) -> bool {
        self.rec.reports.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_survives_text_and_back() {
        let r = Recording {
            device: "17cc:1710 Traktor Kontrol S2 MK3".into(),
            reports: vec![
                (0, vec![1, 0, 0xFF]),
                (10, vec![1, 0x40, 0x0A]),
                (25, vec![2]),
            ],
        };
        let back = Recording::parse(&r.to_text());
        assert_eq!(back, r);
        assert_eq!(back.duration_ms(), 25);
    }

    #[test]
    fn comments_and_garbage_are_skipped() {
        let r = Recording::parse("# x\n  5  01 02  # note\nnot a line\n 7  zz\n 9  03\n");
        assert_eq!(r.reports, vec![(5, vec![1, 2]), (9, vec![3])]);
    }

    #[test]
    fn the_recorder_stamps_reports() {
        let mut rc = Recorder::new("t");
        rc.push(&[1, 2]);
        rc.push(&[3]);
        assert_eq!(rc.len(), 2);
        let r = rc.finish();
        assert_eq!(r.reports[1].1, vec![3]);
        assert!(r.reports[1].0 >= r.reports[0].0);
    }
}
