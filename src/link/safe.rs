//! Safe wrappers around the C functions.

use super::ffi::*;

/// A Link instance. Link's session functions are thread-safe; the audio
/// variants are the ones for the audio thread.
pub struct Link {
    raw: AblLink,
}

// SAFETY: Ableton documents `Link` as usable from several threads (app
// thread functions are thread-safe, the audio functions are real-time safe
// and may run on the audio thread).
unsafe impl Send for Link {}
unsafe impl Sync for Link {}

impl Link {
    /// A new instance with the tempo it starts with (BPM). Not enabled yet.
    pub fn new(bpm: f64) -> Self {
        // SAFETY: plain constructor.
        Self {
            raw: unsafe { abl_link_create(bpm) },
        }
    }

    /// Switch networking on or off.
    pub fn enable(&self, on: bool) {
        unsafe { abl_link_enable(self.raw, on) }
    }

    /// Is Link enabled?
    pub fn is_enabled(&self) -> bool {
        unsafe { abl_link_is_enabled(self.raw) }
    }

    /// Share start and stop with the session.
    pub fn enable_start_stop_sync(&self, on: bool) {
        unsafe { abl_link_enable_start_stop_sync(self.raw, on) }
    }

    /// Is start/stop sharing on?
    pub fn start_stop_sync(&self) -> bool {
        unsafe { abl_link_is_start_stop_sync_enabled(self.raw) }
    }

    /// Other participants in the session.
    pub fn num_peers(&self) -> u64 {
        unsafe { abl_link_num_peers(self.raw) }
    }

    /// Link's clock in microseconds.
    pub fn clock_micros(&self) -> i64 {
        unsafe { abl_link_clock_micros(self.raw) }
    }

    /// The session as the app thread sees it.
    pub fn capture_app(&self, st: &mut SessionState) {
        unsafe { abl_link_capture_app_session_state(self.raw, st.raw) }
    }

    /// Hand a changed session back (app thread).
    pub fn commit_app(&self, st: &SessionState) {
        unsafe { abl_link_commit_app_session_state(self.raw, st.raw) }
    }

    /// The session for the audio thread (real-time safe; `st` made before).
    pub fn capture_audio(&self, st: &mut SessionState) {
        unsafe { abl_link_capture_audio_session_state(self.raw, st.raw) }
    }

    /// Hand a changed session back from the audio thread.
    pub fn commit_audio(&self, st: &SessionState) {
        unsafe { abl_link_commit_audio_session_state(self.raw, st.raw) }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        unsafe { abl_link_destroy(self.raw) }
    }
}

/// A snapshot of the session (tempo, beats, play state) to read and change.
pub struct SessionState {
    raw: AblSessionState,
}

// SAFETY: a state belongs to one owner; it may move between threads.
unsafe impl Send for SessionState {}

impl SessionState {
    /// A new state (allocates: make it beforehand, not in the audio thread).
    pub fn new() -> Self {
        Self {
            raw: unsafe { abl_link_create_session_state() },
        }
    }

    /// Tempo of the session (BPM).
    pub fn tempo(&self) -> f64 {
        unsafe { abl_link_tempo(self.raw) }
    }

    /// Set the tempo of the session at a Link time (µs).
    pub fn set_tempo(&mut self, bpm: f64, at_micros: i64) {
        unsafe { abl_link_set_tempo(self.raw, bpm, at_micros) }
    }

    /// Beat at a Link time for a quantum.
    pub fn beat_at_time(&self, micros: i64, quantum: f64) -> f64 {
        unsafe { abl_link_beat_at_time(self.raw, micros, quantum) }
    }

    /// Phase (0..quantum) at a Link time.
    pub fn phase_at_time(&self, micros: i64, quantum: f64) -> f64 {
        unsafe { abl_link_phase_at_time(self.raw, micros, quantum) }
    }

    /// Link time at which a beat is reached.
    pub fn time_at_beat(&self, beat: f64, quantum: f64) -> i64 {
        unsafe { abl_link_time_at_beat(self.raw, beat, quantum) }
    }

    /// Ask for `beat` at `micros`; Link aligns it to the quantum with the
    /// peers (no jump of the session).
    pub fn request_beat_at_time(&mut self, beat: f64, micros: i64, quantum: f64) {
        unsafe { abl_link_request_beat_at_time(self.raw, beat, micros, quantum) }
    }

    /// Force `beat` at `micros` (jumps the session's timeline).
    pub fn force_beat_at_time(&mut self, beat: f64, micros: u64, quantum: f64) {
        unsafe { abl_link_force_beat_at_time(self.raw, beat, micros, quantum) }
    }

    /// Set the play state at a Link time.
    pub fn set_is_playing(&mut self, playing: bool, micros: u64) {
        unsafe { abl_link_set_is_playing(self.raw, playing, micros) }
    }

    /// Does the session play?
    pub fn is_playing(&self) -> bool {
        unsafe { abl_link_is_playing(self.raw) }
    }

    /// Link time of the last play state change.
    pub fn time_for_is_playing(&self) -> u64 {
        unsafe { abl_link_time_for_is_playing(self.raw) }
    }
}

impl Default for SessionState {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SessionState {
    fn drop(&mut self) {
        unsafe { abl_link_destroy_session_state(self.raw) }
    }
}
