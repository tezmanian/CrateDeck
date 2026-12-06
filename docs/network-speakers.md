# Network speakers (Sonos, DLNA) and the stream server

CrateDeck can play the master on speakers in the local network: **Sonos** players and other **UPnP-AV / DLNA**
renderers (AV receivers, smart TVs). Everything about streaming is in one place: **Settings → Streaming**
(network speakers, going live to Icecast/Shoutcast, the local stream server, the network monitor).

> AirPlay was removed (it was only used for a short time and is not needed: Sonos is played over UPnP). AirPlay 2 is
> not planned. Settings files with old AirPlay entries still load; the entries are ignored.

Meant for **Automix and parties**: the audience hears the mix several seconds late (Sonos typically 5–8 s), the
headphones stay undelayed. The top bar shows "Network: 2 speakers · about 6 s delay" (click: Settings → Streaming).
The delay is an estimate (buffer of CrateDeck plus the typical buffer of the speaker); it can be set in the settings
and only changes the display.

## Settings → Streaming

1. **Network speakers:** one list (name/room, route, status, volume, delay).
   * **Sonos groups** are one line with the rooms underneath; each room has its own volume. CrateDeck sends to the
     group's **coordinator** (Sonos answers `701` otherwise); its rooms play along. Grouping rooms is done in the
     Sonos app (the crate can join a room to a group, `renderer::join_group`, but the app does not offer it).
   * **Status:** playing, connecting, error (with the reason), "not supported" (no AVTransport service).
   * **Output:** "also the sound card" or "network only" (sound card: headphones only).
   * The choice is saved and connected again at start as soon as the devices are found.
2. **Go live (Icecast / Shoutcast):** profiles, format, bitrate, titles – unchanged, see `README.md`.
3. **Local stream server:** what CrateDeck itself offers on the network.
   * **Network card:** the address the server listens on. "Automatic" = the card each speaker is reached on (one
     server per card); a chosen card is used for all. The server never listens on all interfaces.
   * **Port:** 0 = a free port; a fixed port is used as set.
   * **Address:** the stream URL (with a random token) to copy, e.g. for another player in the network (VLC, a
     radio client). Listeners connected are counted. "Offer the stream even without a chosen speaker" keeps the
     server running without speakers.
   * **Format:** MP3, 320 kbit/s, 44.1 kHz (fixed; the most reliable on Sonos).
4. **Network monitor** (collapsed): what the devices announce (UPnP descriptions, Sonos groups), with a copy button,
   for bug reports.

## How the Sonos path works

1. **Search** (`ssdp`, `discovery`): `M-SEARCH` for `MediaRenderer:1` and `ZonePlayer:1` to `239.255.255.250:1900` from
   every network interface of the computer, listening for `NOTIFY` too, every 30 s again. The interface a device
   answers on is remembered (the stream URL is built on it).
2. **Description** (`device`): `http://<ip>:1400/xml/device_description.xml` gives name/room, model, UDN and the
   control URLs of `AVTransport`, `RenderingControl` and `ZoneGroupTopology`.
3. **Groups** (`sonos`): `GetZoneGroupState` every 10 s; the coordinator is addressed, bonded players (stereo pair,
   sub) are not rooms of their own.
4. **Stream** (`server`): the master (always the real master – also in the sandbox – from the same tap as recording and
   broadcast) is encoded **once** to MP3 and handed to all connected speakers. The server serves only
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

### "Network only" and "no audio device"

"Network only" mutes the sound card's master (the headphones keep playing); the master tap – the source of the stream,
the recording and the live broadcast – always carries the real master. The option *Settings → Audio → Use no audio
device* runs the engine on a timer without a sound card, so the network can be the only output. Both are tested
(`engine::network_only_mutes_the_sound_card_but_not_the_master_tap`, the allocation test with the mute switched while
running, `core-audio/tests/device.rs` for the silent output).

## Firewall and network

* **Windows:** when the stream server starts for the first time Windows asks whether CrateDeck may listen on the
  network. Allow it (private networks): the **speakers fetch the sound from this computer**. Without it the Sonos
  answers error 716 or nothing plays.
* SSDP (UDP 1900, multicast) must reach the devices. Guest networks, VLANs and some access points block multicast:
  then no speaker is found.
* The computer and the speakers must be in the same network. With several network cards CrateDeck searches on all
  and uses the one the speaker answered on (or the one chosen in the stream server settings).

## Limits

* The delay is several seconds. Not for live playing on the master; headphones are undelayed.
* One format: MP3 320 kbit/s. FLAC over HTTP was left out: no device was available to show that a Sonos plays it
  reliably.
* Group handling is read-only in CrateDeck. Sonos' own cloud services are not used.
* Only Windows was built and tested, and **no real speaker was available**: all tests run against the pretend Sonos
  in `crates/upnp-out/src/testrenderer.rs` (it answers the search, serves the description, takes the SOAP calls and
  fetches the stream with ICY metadata like a Sonos). The sample XML in the tests is written after the public
  descriptions of the formats, not copied from devices. See `docs/QA.md` (11c) for the checklist with a real Sonos.

## Tests

`cargo test -p upnp-out`: SSDP answers and `NOTIFY`, device descriptions (Sonos and generic), zone group state,
SOAP envelopes/answers/faults, DIDL-Lite with `&`, `<` and umlauts, the stream server (valid frames, ICY blocks at
the right distance, title change, two clients, a slow client cut off, wrong token → 404), and the whole path
(search over loopback → `SetAVTransportURI` → `Play` → data arrives → titles/volume/groups → `Stop`, refusal,
restart after a dropped stream). In the app: the list of speakers and groups, the settings (also an old file with
AirPlay entries) and the real LAME encoder behind the server.
