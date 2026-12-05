//! Live broadcast to Icecast and Shoutcast: encoders, protocols, the sender
//! thread, saved profiles, and the "which track is heard" logic. Uses the
//! master tap; nothing here runs in the audio callback.

pub mod encode;
pub mod leading;
pub mod ogg;
pub mod profiles;
pub mod protocol;
pub mod sender;
