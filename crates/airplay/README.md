# airplay

An AirPlay 1 (RAOP) sender for CrateDeck. MIT OR Apache-2.0, no dependency on
the app: audio comes in through the `PcmSource` trait.

* **Discovery** – DNS-SD `_raop._tcp` (`mdns-sd`), TXT records read into
  `DeviceInfo`; devices that only speak AirPlay 2 are recognised and marked.
* **Session** – RTSP over TCP: `OPTIONS`, `ANNOUNCE` (SDP, ALAC or PCM,
  RSA-encrypted AES key), `SETUP`, `RECORD`, `SET_PARAMETER` (volume, DMAP
  track information), `TEARDOWN`; Digest authentication for passwords.
* **Audio** – 44.1 kHz, 16 bit, stereo, 352 frames per packet; ALAC in its
  uncompressed frame form, or big-endian PCM; AES-128-CBC when the speaker
  wants it. The input is resampled with `rubato`; the ratio is nudged by the
  queue fill (`rate.rs`).
* **Timing** – one time base for all speakers, sync packets on the control
  port, answers to timing requests, resend from the last 512 packets.
* **`testrx`** – a receiver for tests (local TCP and UDP) that checks the
  order of requests, decrypts and decodes the audio, asks for resends and can
  cut the connection. The sender is tested against it in CI.

`Sender` is the trait one kind of speaker connection implements; AirPlay 2
would be a second implementation.

## Sources

Written from public descriptions only; no code of other projects was copied.

* The unofficial AirPlay protocol documentation of the *openairplay* project
  ("airplay-spec", RAOP chapters): message flow, SDP, packet layouts, sync and
  timing packets, resend requests, the RAOP RSA public key.
* RTSP – RFC 2326, RTP – RFC 3550, HTTP Digest – RFC 2617, SDP – RFC 4566,
  NTP time format – RFC 5905.
* Apple Lossless: Apple's open ALAC documentation (frame syntax of the
  uncompressed "escape" frame).
* DMAP tag layout from the public DAAP/DMAP descriptions.
* Behaviour of real receivers was checked against the *shairport-sync*
  documentation (what it advertises in `_raop._tcp`).

## Status

Tested against the built-in test receiver. Not yet verified with real
speakers – see `docs/airplay.md` for the list of tested devices.
