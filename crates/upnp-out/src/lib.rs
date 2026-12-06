//! # upnp-out
//!
//! Network speakers over **UPnP-AV / DLNA** – and with it **Sonos**, which
//! cannot take AirPlay 1 but plays HTTP streams and is controlled by UPnP.
//!
//! * [`ssdp`] / [`discovery`] – finding renderers (`M-SEARCH`, `NOTIFY`, all
//!   network interfaces, every 30 s);
//! * [`device`] – the device description (name, room, model, services);
//! * [`soap`] / [`renderer`] – `AVTransport` and `RenderingControl` calls
//!   (`SetAVTransportURI`, `Play`, `Stop`, volume, mute), UPnP errors in
//!   plain words;
//! * [`sonos`] – zone groups (the coordinator must be addressed);
//! * [`server`] – the HTTP stream server (one encoded stream for all
//!   speakers, ICY titles, a random token in the path, nothing else served);
//! * [`testrenderer`] – a pretend Sonos for tests of the whole path.
//!
//! The crate does no audio encoding: the caller pushes encoded MP3 into a
//! [`server::Hub`]. Nothing here runs in an audio callback.

pub mod device;
pub mod didl;
pub mod discovery;
pub mod http;
pub mod mp3;
pub mod renderer;
pub mod server;
pub mod soap;
pub mod sonos;
pub mod ssdp;
pub mod testrenderer;
pub mod xml;

pub use device::{Device, Kind};
pub use server::{Hub, StreamServer};
