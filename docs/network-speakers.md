# Network speakers: AirPlay, Sonos, DLNA

CrateDeck can play the master on speakers in the local network. There are two ways, both in one list
(*Settings → Audio → Network speakers*):

| Route | For | How | Typical delay |
|---|---|---|---|
| **AirPlay 1** (`crates/airplay`) | AirPort Express, shairport-sync, many AV receivers, some Apple TV settings | CrateDeck sends the audio itself (RAOP). See [airplay.md](airplay.md). | about 2 s |
| **Sonos** (`crates/upnp-out`) | Sonos players and groups | CrateDeck serves the master as an HTTP stream; the Sonos is told over UPnP to play it like an internet radio | about 5–8 s |
| **DLNA / UPnP-AV** (`crates/upnp-out`) | AV receivers, smart TVs, other "MediaRenderer" devices | the same stream, plain `http://` URL | depends on the device |

Both are meant for **Automix and parties**: the audience hears the mix a few seconds late, the headphones stay
undelayed. The top bar shows "Network: 2 speakers · about 6 s delay". The delay of Sonos/DLNA is an estimate
(buffer of CrateDeck plus the typical buffer of the speaker); it can be set in the settings and only changes the
display.

Sonos itself writes that it accepts AirPlay 1 from macOS only with possible delays or dropouts, and its newer
models speak AirPlay 2, which CrateDeck does not. **For Sonos, UPnP is the recommended route** and the one CrateDeck
uses: a Sonos is shown once, as "Sonos", even if it also announces itself as an AirPlay device.

## The common list

One line per device, with the route that works:

* **Sonos groups** are one line with the rooms underneath; each room has its own volume. CrateDeck sends to the
  group's **coordinator** (Sonos answers `701` otherwise); its rooms play along. Grouping rooms is done in the Sonos
  app (the crate can join a room to a group, `renderer::join_group`, but the app does not offer it).
* A device found over both routes is shown **once**, matched by address or name. A Sonos always goes over UPnP.
  A DLNA renderer that also takes AirPlay 1 is shown as AirPlay (volume, titles, tight timing).
* **Status:** playing, connecting, error (with the reason), "not supported" (with the reason: AirPlay 2 only,
  format, no AVTransport service).
* **Output:** "also the sound card" or "network only" (sound card: headphones only), for both routes.
* The choice is saved and connected again at start as soon as the devices are found.

### AirPlay 2 devices that accept AirPlay 1

Some devices announce "AirPlay 2 only" in their DNS-SD record and accept AirPlay 1 anyway (with possible dropouts).
Each such device has a checkbox **"Try AirPlay 1 anyway"**. To find out what a device really announces, the
**network monitor** (checkbox under the list) shows every TXT entry of the AirPlay records and the description of
every UPnP device, with a copy button – attach it to a bug report.

## How the Sonos path works

1. **Search** (`ssdp`, `discovery`): `M-SEARCH` for `MediaRenderer:1` and `ZonePlayer:1` to `239.255.255.250:1900` from
   every network interface of the computer, listening for `NOTIFY` too, every 30 s again. The interface a device
   answers on is remembered (the stream URL is built on it).
2. **Description** (`device`): `http://<ip>:1400/xml/device_description.xml` gives name/room, model, UDN and the
   control URLs of `AVTransport`, `RenderingControl` and `ZoneGroupTopology`.
3. **Groups** (`sonos`): `GetZoneGroupState` every 10 s; the coordinator is addressed, bonded players (stereo pair,
   sub) are not rooms of their own.
4. **Stream** (`server`): the master (always the real master – also in the sandbox – from the same tap as recording,
   broadcast and AirPlay) is encoded **once** to MP3 (320 kbit/s, 44.1 kHz, LAME) and handed to all connected speakers.
   The server listens only on the interface the speakers are reached on (not on all), on a free port, and serves only
   `/<random token>/stream.mp3` – no files, everything else is a 404. With `Icy-MetaData: 1` the title that is heard
   (the leading track or Automix, the same logic as "Go live") comes as ICY metadata, so the Sonos app shows it.
   A slow client is cut off without disturbing the others.
5. **Control** (`soap`, `renderer`): `SetAVTransportURI` with `x-rincon-mp3radio://<host>:<port>/<token>/stream.mp3`
   (Sonos treats it like internet radio and keeps it open; other renderers get `http://…` with
   `protocolInfo http-get:*:audio/mpeg:*`), DIDL-Lite metadata (title "CrateDeck", class audio broadcast), `Play`.
   Volume and mute through `RenderingControl`. UPnP errors are turned into plain words (e.g. 714: the format is
   not played; 716: the stream was not found – can the speaker reach this computer? firewall).
6. **Keeping it playing:** a session per speaker asks the state every 1.5 s; when it stops by itself (connection
   dropped) CrateDeck sends `Play` again, and starts from the beginning if that is refused.

Nothing of this runs in the audio callback; the network threads work on the tap's copy of the master.

## Firewall and network

* **Windows:** when the stream server starts for the first time Windows asks whether CrateDeck may listen on the
  network. Allow it (private networks): the **speakers fetch the sound from this computer**. Without it the Sonos
  answers error 716 or nothing plays.
* SSDP (UDP 1900, multicast) and mDNS (UDP 5353) must reach the devices. Guest networks, VLANs and some access
  points block multicast: then no speaker is found.
* The computer and the speakers must be in the same network. With several network cards CrateDeck searches on all
  and uses the one the speaker answered on.

## Limits

* The delay is several seconds. Not for live playing on the master; headphones are undelayed.
* One format: MP3 320 kbit/s (the most reliable on Sonos). FLAC over HTTP was left out: no device was available to
  show that a Sonos plays it reliably.
* AirPlay 2 and Sonos' own cloud services are not used. Group handling is read-only in CrateDeck.
* Only Windows was built and tested, and **no real speaker was available**: all tests run against the pretend Sonos
  in `crates/upnp-out/src/testrenderer.rs` (it answers the search, serves the description, takes the SOAP calls and
  fetches the stream with ICY metadata like a Sonos). The sample XML in the tests is written after the public
  descriptions of the formats, not copied from devices. See `docs/QA.md` for the checklist with a real Sonos.

## Tests

`cargo test -p upnp-out`: SSDP answers and `NOTIFY`, device descriptions (Sonos and generic), zone group state,
SOAP envelopes/answers/faults, DIDL-Lite with `&`, `<` and umlauts, the stream server (valid frames, ICY blocks at
the right distance, title change, two clients, a slow client cut off, wrong token → 404), and the whole path
(search over loopback → `SetAVTransportURI` → `Play` → data arrives → titles/volume/groups → `Stop`, refusal,
restart after a dropped stream). In the app: the merge of both lists and the real LAME encoder behind the server.
