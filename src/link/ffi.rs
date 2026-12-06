//! The functions of Ableton Link's official C extension `abl_link`, declared
//! by hand after `third_party/link/extensions/abl_link/include/abl_link.h`
//! (Link 3.1.5). No bindgen. Only what CrateDeck uses.

use std::os::raw::c_void;

/// `struct abl_link { void *impl; }`
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AblLink {
    pub impl_: *mut c_void,
}

/// `struct abl_link_session_state { void *impl; }`
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AblSessionState {
    pub impl_: *mut c_void,
}

extern "C" {
    pub fn abl_link_create(bpm: f64) -> AblLink;
    pub fn abl_link_destroy(link: AblLink);
    pub fn abl_link_is_enabled(link: AblLink) -> bool;
    pub fn abl_link_enable(link: AblLink, enable: bool);
    pub fn abl_link_is_start_stop_sync_enabled(link: AblLink) -> bool;
    pub fn abl_link_enable_start_stop_sync(link: AblLink, enabled: bool);
    pub fn abl_link_num_peers(link: AblLink) -> u64;
    pub fn abl_link_clock_micros(link: AblLink) -> i64;

    pub fn abl_link_create_session_state() -> AblSessionState;
    pub fn abl_link_destroy_session_state(state: AblSessionState);
    pub fn abl_link_capture_audio_session_state(link: AblLink, state: AblSessionState);
    pub fn abl_link_commit_audio_session_state(link: AblLink, state: AblSessionState);
    pub fn abl_link_capture_app_session_state(link: AblLink, state: AblSessionState);
    pub fn abl_link_commit_app_session_state(link: AblLink, state: AblSessionState);

    pub fn abl_link_tempo(state: AblSessionState) -> f64;
    pub fn abl_link_set_tempo(state: AblSessionState, bpm: f64, at_time: i64);
    pub fn abl_link_beat_at_time(state: AblSessionState, time: i64, quantum: f64) -> f64;
    pub fn abl_link_phase_at_time(state: AblSessionState, time: i64, quantum: f64) -> f64;
    pub fn abl_link_time_at_beat(state: AblSessionState, beat: f64, quantum: f64) -> i64;
    pub fn abl_link_request_beat_at_time(
        state: AblSessionState,
        beat: f64,
        time: i64,
        quantum: f64,
    );
    pub fn abl_link_force_beat_at_time(state: AblSessionState, beat: f64, time: u64, quantum: f64);
    pub fn abl_link_set_is_playing(state: AblSessionState, is_playing: bool, time: u64);
    pub fn abl_link_is_playing(state: AblSessionState) -> bool;
    pub fn abl_link_time_for_is_playing(state: AblSessionState) -> u64;
}
