//! Ableton Link: tempo and phase shared with other programs on the network.
//!
//! Link is a C++ library (GPL-2.0-or-later) compiled by `build.rs` with the
//! C++ compiler Rust needs anyway (`third_party/link`, the official C
//! extension `abl_link`); the few functions CrateDeck uses are declared by
//! hand in [`ffi`]. Without the submodule the app is built without Link
//! ([`available`] is `false`).
//!
//! "Ableton Link" is a name of Ableton AG; it is used here to say that
//! CrateDeck can sync with it (see `docs/sync.md`).

mod app;
pub mod control;
#[cfg(has_link)]
#[allow(dead_code)] // the whole C API is declared, also the audio variants
pub mod ffi;
#[cfg(has_link)]
#[allow(dead_code)] // complete wrapper; not every function is used yet
mod safe;
#[cfg(has_link)]
pub mod sync;

#[cfg(has_link)]
pub use safe::{Link, SessionState};

/// Is Link part of this build?
pub const fn available() -> bool {
    cfg!(has_link)
}

#[cfg(all(test, has_link))]
mod tests {
    use super::*;
    use std::mem::size_of;

    /// The structs of the C header hold one pointer each.
    #[test]
    fn the_declarations_match_the_header() {
        assert_eq!(size_of::<ffi::AblLink>(), size_of::<*mut u8>());
        assert_eq!(size_of::<ffi::AblSessionState>(), size_of::<*mut u8>());
    }

    /// Create Link, read the tempo and the clock, destroy it: a wrong
    /// declaration shows up here at once.
    #[test]
    fn link_starts_reports_its_tempo_and_stops() {
        let link = Link::new(127.5);
        assert!(!link.is_enabled());
        assert_eq!(link.num_peers(), 0);
        let mut st = SessionState::new();
        link.capture_app(&mut st);
        assert!((st.tempo() - 127.5).abs() < 1e-9, "{}", st.tempo());
        let t0 = link.clock_micros();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let t1 = link.clock_micros();
        assert!((15_000..200_000).contains(&(t1 - t0)), "{}", t1 - t0);
        // The beat advances with the tempo: 127.5 BPM = 2.125 beats per second.
        let b0 = st.beat_at_time(t0, 4.0);
        let b1 = st.beat_at_time(t0 + 1_000_000, 4.0);
        assert!((b1 - b0 - 2.125).abs() < 1e-4, "{}", b1 - b0);
        // Tempo changes go through a committed session state.
        st.set_tempo(100.0, link.clock_micros());
        link.commit_app(&st);
        let mut again = SessionState::new();
        link.capture_app(&mut again);
        assert!((again.tempo() - 100.0).abs() < 1e-9);
        // Phase and beat agree (quantum 4).
        let t = link.clock_micros();
        let (b, p) = (again.beat_at_time(t, 4.0), again.phase_at_time(t, 4.0));
        assert!((b.rem_euclid(4.0) - p).abs() < 1e-6);
        // The audio variant can be used with a state made beforehand.
        let mut audio = SessionState::new();
        link.capture_audio(&mut audio);
        assert!((audio.tempo() - 100.0).abs() < 1e-9);
    }
}
