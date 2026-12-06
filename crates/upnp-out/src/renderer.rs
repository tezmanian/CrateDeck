//! Controlling one renderer: tell it to play our stream, stop, volume,
//! mute, state; for Sonos the zone group and grouping rooms.

use std::time::Duration;

use crate::device::{Device, Kind};
use crate::soap::{self, arg, Error, AV_TRANSPORT, RENDERING_CONTROL, ZONE_TOPOLOGY};
use crate::{didl, sonos};

/// Time limit of one call.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// The URI a renderer is given for our stream: Sonos plays
/// `x-rincon-mp3radio://` like an internet radio and keeps it open; other
/// renderers get the plain `http://` URL.
pub fn media_uri(http_url: &str, kind: Kind) -> String {
    match (kind, http_url.strip_prefix("http://")) {
        (Kind::Sonos, Some(rest)) => format!("x-rincon-mp3radio://{rest}"),
        _ => http_url.to_string(),
    }
}

/// What `GetTransportInfo` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    /// Playing.
    Playing,
    /// Stopped / paused / no media.
    Stopped,
    /// Loading.
    Transitioning,
    /// Anything else (the device's word).
    Other(String),
}

fn av(d: &Device) -> Result<soap::Endpoint, Error> {
    d.av()
        .ok_or_else(|| Error::Protocol("kein AVTransport-Dienst".into()))
}

fn rc(d: &Device) -> Result<soap::Endpoint, Error> {
    d.rc()
        .ok_or_else(|| Error::Protocol("kein RenderingControl-Dienst".into()))
}

/// Give the renderer our stream and start it.
pub fn play_stream(d: &Device, http_url: &str, title: &str) -> Result<(), Error> {
    let uri = media_uri(http_url, d.kind);
    let meta = didl::radio(title, &uri, "audio/mpeg");
    soap::call(
        &av(d)?,
        AV_TRANSPORT,
        "SetAVTransportURI",
        &[
            ("InstanceID", "0"),
            ("CurrentURI", &uri),
            ("CurrentURIMetaData", &meta),
        ],
        TIMEOUT,
    )?;
    play(d)
}

/// `Play`.
pub fn play(d: &Device) -> Result<(), Error> {
    soap::call(
        &av(d)?,
        AV_TRANSPORT,
        "Play",
        &[("InstanceID", "0"), ("Speed", "1")],
        TIMEOUT,
    )?;
    Ok(())
}

/// `Stop`.
pub fn stop(d: &Device) -> Result<(), Error> {
    soap::call(
        &av(d)?,
        AV_TRANSPORT,
        "Stop",
        &[("InstanceID", "0")],
        TIMEOUT,
    )?;
    Ok(())
}

/// `GetTransportInfo`.
pub fn transport(d: &Device) -> Result<Transport, Error> {
    let out = soap::call(
        &av(d)?,
        AV_TRANSPORT,
        "GetTransportInfo",
        &[("InstanceID", "0")],
        TIMEOUT,
    )?;
    Ok(match arg(&out, "CurrentTransportState").unwrap_or("") {
        "PLAYING" => Transport::Playing,
        "STOPPED" | "PAUSED_PLAYBACK" | "NO_MEDIA_PRESENT" | "PAUSED" => Transport::Stopped,
        "TRANSITIONING" => Transport::Transitioning,
        o => Transport::Other(o.to_string()),
    })
}

/// Volume 0..100 of the master channel.
pub fn volume(d: &Device) -> Result<u8, Error> {
    let out = soap::call(
        &rc(d)?,
        RENDERING_CONTROL,
        "GetVolume",
        &[("InstanceID", "0"), ("Channel", "Master")],
        TIMEOUT,
    )?;
    arg(&out, "CurrentVolume")
        .and_then(|v| v.trim().parse().ok())
        .ok_or_else(|| Error::Protocol("keine Lautstärke".into()))
}

/// Set the volume 0..100.
pub fn set_volume(d: &Device, volume: u8) -> Result<(), Error> {
    soap::call(
        &rc(d)?,
        RENDERING_CONTROL,
        "SetVolume",
        &[
            ("InstanceID", "0"),
            ("Channel", "Master"),
            ("DesiredVolume", &volume.min(100).to_string()),
        ],
        TIMEOUT,
    )?;
    Ok(())
}

/// Is it muted?
pub fn mute(d: &Device) -> Result<bool, Error> {
    let out = soap::call(
        &rc(d)?,
        RENDERING_CONTROL,
        "GetMute",
        &[("InstanceID", "0"), ("Channel", "Master")],
        TIMEOUT,
    )?;
    Ok(arg(&out, "CurrentMute").is_some_and(|v| v.trim() == "1"))
}

/// Mute or unmute.
pub fn set_mute(d: &Device, on: bool) -> Result<(), Error> {
    soap::call(
        &rc(d)?,
        RENDERING_CONTROL,
        "SetMute",
        &[
            ("InstanceID", "0"),
            ("Channel", "Master"),
            ("DesiredMute", if on { "1" } else { "0" }),
        ],
        TIMEOUT,
    )?;
    Ok(())
}

/// The Sonos zone groups as this player sees them.
pub fn zone_groups(d: &Device) -> Result<Vec<sonos::Group>, Error> {
    let ep = d
        .topology()
        .ok_or_else(|| Error::Protocol("kein ZoneGroupTopology-Dienst".into()))?;
    let out = soap::call(&ep, ZONE_TOPOLOGY, "GetZoneGroupState", &[], TIMEOUT)?;
    let state = arg(&out, "ZoneGroupState").unwrap_or("");
    sonos::parse_zone_group_state(state).map_err(Error::Protocol)
}

/// Make `member` play what `coordinator_uuid` plays (join its group).
pub fn join_group(member: &Device, coordinator_uuid: &str) -> Result<(), Error> {
    let uri = format!("x-rincon:{coordinator_uuid}");
    soap::call(
        &av(member)?,
        AV_TRANSPORT,
        "SetAVTransportURI",
        &[
            ("InstanceID", "0"),
            ("CurrentURI", &uri),
            ("CurrentURIMetaData", ""),
        ],
        TIMEOUT,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sonos_gets_the_radio_scheme_others_plain_http() {
        let u = "http://192.168.1.5:8123/tok/stream.mp3";
        assert_eq!(
            media_uri(u, Kind::Sonos),
            "x-rincon-mp3radio://192.168.1.5:8123/tok/stream.mp3"
        );
        assert_eq!(media_uri(u, Kind::Renderer), u);
    }
}
