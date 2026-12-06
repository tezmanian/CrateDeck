//! HID controllers for CrateDeck.
//!
//! Some controllers (Native Instruments Traktor Kontrol S2/S3/S4, Z1, F1,
//! older Hercules devices, CDJs in HID mode) do not speak MIDI but HID: the
//! device sends *input reports* (buttons, wheels with counters, faders) and
//! takes *output reports* (LEDs). This crate has
//!
//! * [`model`] – how a device is described and recognised (vendor, product,
//!   usage page, usage, interface) – pure, no hardware needed;
//! * [`rec`] – the text format for recordings of input reports, for tests
//!   without a device and for bug reports from people who have one;
//! * [`hints`] – what to tell the user when the system refuses access, and
//!   the udev rules for Linux;
//! * [`device`] (feature `device`, on by default) – discovery and one
//!   reader/writer thread per device with `hidapi`: reading with a time
//!   limit, writing through a queue, unplugging detected.
//!
//! Nothing here runs in an audio callback.

pub mod hints;
pub mod model;
pub mod rec;

#[cfg(feature = "device")]
pub mod device;

pub use model::{matches, DeviceInfo, Match};
