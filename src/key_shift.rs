//! Key Shift and Key Sync on a deck.
//!
//! The math (transposing keys, the played key, choosing the Key Sync shift)
//! lives in [`analysis::key`]; this module reads the deck state and writes the
//! `key_shift` parameter of the engine.

use analysis::key::{key_sync_shift, tempo_semitones};
use analysis::{MusicalKey, PlayedKey};
use core_audio::NUM_DECKS;

use crate::app::CrateDeckApp;
use crate::control::Ctl;
use crate::i18n::tr;
use crate::shortcuts::deck_letter;

/// Range of the key shift in semitones.
pub const KEY_SHIFT_MAX: f32 = 12.0;
/// From this shift on, artefacts may become audible (shown in yellow).
pub const KEY_SHIFT_WARN: i32 = 3;

impl Ctl {
    /// Current key shift of a deck in whole semitones.
    pub fn key_shift(&self, d: usize) -> i32 {
        self.engine.shared.decks[d].key_shift.get().round() as i32
    }

    /// Set the key shift (clamped to ±12). Clears the Key Sync state.
    pub fn set_key_shift(&self, d: usize, semitones: i32) {
        if d < NUM_DECKS {
            let v = (semitones as f32).clamp(-KEY_SHIFT_MAX, KEY_SHIFT_MAX);
            self.engine.shared.decks[d].key_shift.set(v);
            self.state.key_synced[d].set(false);
        }
    }

    /// Move the key by `delta` semitones.
    pub fn key_step(&self, d: usize, delta: i32) {
        if d < NUM_DECKS {
            self.set_key_shift(d, self.key_shift(d) + delta);
        }
    }
}

impl CrateDeckApp {
    /// The key deck `d` plays right now (analysed key + key shift + tempo
    /// part without keylock). `None` without a loaded, analysed track.
    pub fn played_key(&self, d: usize) -> Option<PlayedKey> {
        let l = self.decks.get(d)?.loaded.as_ref()?;
        let key = MusicalKey::parse(&l.key)?;
        let sh = &self.engine.shared;
        let p = &sh.decks[d];
        Some(PlayedKey::new(
            key,
            p.key_shift.get().round(),
            sh.deck_status[d].tempo.get(),
            p.keylock.get(),
        ))
    }

    /// Camelot code of the played key (for filters and colours).
    pub fn played_camelot(&self, d: usize) -> Option<String> {
        self.played_key(d).map(|k| k.played.camelot_string())
    }

    /// Played key of the "other" deck for `d` (first other deck with a key).
    pub fn other_played_camelot(&self, d: usize) -> Option<String> {
        if self.cfg.decks() == 4 {
            // The Key Sync reference (sync master / playing deck), else the
            // deck shown on the other side.
            let other_side = self.ctl.side_deck(1 - d % 2);
            return self
                .key_reference(d)
                .and_then(|r| self.played_camelot(r))
                .or_else(|| self.played_camelot(other_side));
        }
        (0..NUM_DECKS)
            .filter(|&o| o != d)
            .find_map(|o| self.played_camelot(o))
    }

    /// Reference deck for Key Sync: the other deck if it plays, else the
    /// SYNC master.
    fn key_reference(&self, d: usize) -> Option<usize> {
        let st = &self.engine.shared.deck_status;
        let count = self.cfg.decks();
        let master =
            (0..count).find(|&o| o != d && st[o].leader.get() && self.decks[o].loaded.is_some());
        if count == 4 {
            // Four decks: the sync master, else the first other playing deck.
            return master.or_else(|| {
                (0..count)
                    .filter(|&o| o != d && self.decks[o].loaded.is_some())
                    .find(|&o| st[o].playing.get())
            });
        }
        // Two decks: the other deck if it plays, else the sync master.
        (0..count)
            .filter(|&o| o != d && self.decks[o].loaded.is_some())
            .find(|&o| st[o].playing.get())
            .or(master)
    }

    /// KEY SYNC: match the key of the reference deck with the smallest
    /// shift (target from the settings). Pressed again: back to 0.
    pub fn key_sync(&mut self, d: usize) -> Result<String, String> {
        if self.ctl.state.key_synced[d].get() && self.ctl.key_shift(d) != 0 {
            self.ctl.set_key_shift(d, 0);
            return Ok(tf!(
                "Deck {}: Key Shift zurückgesetzt",
                "Deck {}: key shift reset",
                deck_letter(d)
            ));
        }
        let own = self
            .played_key(d)
            .ok_or_else(|| tr("Keine Tonart – Track noch nicht analysiert").to_string())?;
        let r = self
            .key_reference(d)
            .ok_or_else(|| tr("Key Sync: kein laufendes Deck und kein SYNC-Master").to_string())?;
        let reference = self
            .played_key(r)
            .ok_or_else(|| tr("Key Sync: das andere Deck hat keine Tonart").to_string())?;
        let sh = &self.engine.shared;
        let tempo = tempo_semitones(sh.deck_status[d].tempo.get(), sh.decks[d].keylock.get());
        let shift = key_sync_shift(
            own.analysed,
            tempo,
            reference.played,
            self.cfg.key_sync_target,
        )
        .ok_or_else(|| {
            tf!(
                "Key Sync: keine passende Tonart innerhalb ±6 Halbtöne zu {}",
                "Key sync: no matching key within ±6 semitones of {}",
                reference.played.camelot_string()
            )
        })?;
        self.ctl.set_key_shift(d, shift);
        self.ctl.state.key_synced[d].set(true);
        let now = self
            .played_key(d)
            .map(|k| k.played.camelot_string())
            .unwrap_or_default();
        Ok(tf!(
            "Deck {}: Key Sync {:+} → {} (Referenz Deck {} {})",
            "Deck {}: key sync {:+} → {} (reference deck {} {})",
            deck_letter(d),
            shift,
            now,
            deck_letter(r),
            reference.played.camelot_string()
        ))
    }

    /// Key Sync with the result in the status line.
    pub fn key_sync_status(&mut self, d: usize) {
        match self.key_sync(d) {
            Ok(m) => self.set_status(m, false),
            Err(e) => self.set_status(e, true),
        }
    }
}

/// Chip text: analysed key plus shift, e.g. "9A +1" ("≈" if the played key
/// is more than 25 cent off).
pub fn chip_text(k: &PlayedKey, shift: i32, camelot: bool) -> String {
    let base = crate::ui::key_text(&k.analysed.camelot_string(), camelot);
    let approx = if k.approximate() { "≈" } else { "" };
    let mut s = if shift == 0 {
        base
    } else {
        format!("{base} {shift:+}")
    };
    // Without keylock the tempo moves the key too: show where it lands.
    if k.played != k.analysed.transposed(shift) || k.approximate() {
        let played = crate::ui::key_text(&k.played.camelot_string(), camelot);
        s.push_str(&format!(" → {approx}{played}"));
    }
    s
}

/// Tooltip: the played key with its name, e.g. "10A – h-Moll".
pub fn played_tooltip(k: &PlayedKey) -> String {
    let name = k.played.long_name(!crate::i18n::is_en());
    let mut s = tf!(
        "Gespielt: {} – {name}",
        "Playing: {} – {name}",
        k.played.camelot_string()
    );
    if k.approximate() {
        s.push_str(&tf!(
            " ({:+.0} Cent daneben)",
            " ({:+.0} cent off)",
            k.cents
        ));
    }
    s
}
