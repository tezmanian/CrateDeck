//! # airplay
//!
//! An AirPlay 1 (RAOP) sender, written from the public protocol
//! descriptions (see README.md). It finds speakers with DNS-SD, opens an
//! RTSP session per speaker, sends ALAC/PCM packets in real time with a
//! shared time base and answers the speaker's timing and resend requests.
//!
//! The crate does not know the app: audio arrives through [`PcmSource`].

pub mod alac;
pub mod crypto;
pub mod discovery;
pub mod rate;
pub mod rtp;
pub mod rtsp;
pub mod sdp;
pub mod session;
pub mod stream;
pub mod testrx;
pub mod txt;

pub use stream::{
    DeviceSpec, DeviceState, DeviceStatus, Output, OutputConfig, PcmBlock, PcmSource,
};
pub use txt::{DeviceInfo, Support};

/// Errors of a session.
#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum Error {
    /// Network problem.
    #[error("{0}")]
    Io(String),
    /// The speaker refused (status and reason).
    #[error("{0}")]
    Refused(String),
    /// Wrong or missing password.
    #[error("password")]
    Password,
    /// The speaker is in use by another sender.
    #[error("busy")]
    Busy,
    /// Something in the answer we did not understand.
    #[error("{0}")]
    Protocol(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

/// One way of sending to one speaker. AirPlay 1 is [`session::RaopSender`];
/// AirPlay 2 would be a second implementation.
pub trait Sender: Send {
    /// Open the session; afterwards audio can be sent. `next` is the packet
    /// that will be sent first.
    fn connect(&mut self, next: &rtp::Packet) -> Result<(), Error>;
    /// Send one audio packet (the device-ready form is made inside).
    fn send(&mut self, packet: &rtp::Packet) -> Result<(), Error>;
    /// Set the volume 0..1.
    fn set_volume(&mut self, volume: f32) -> Result<(), Error>;
    /// Track information to show on the speaker.
    fn set_metadata(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        rtp_time: u32,
    ) -> Result<(), Error>;
    /// Housekeeping that has to happen regularly (sync packets, answering
    /// timing and resend requests, keep-alive). Call every few ms.
    fn service(&mut self) -> Result<(), Error>;
    /// Delay between sending and sound from the speaker (seconds): our
    /// target latency, at least what the speaker asked for.
    fn latency(&self) -> f64;
    /// Close the session.
    fn close(&mut self);
}
