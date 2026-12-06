# AirPlay output

> AirPlay is one of two routes of the common list **Network speakers** (the other one is Sonos/DLNA over UPnP, see
> [network-speakers.md](network-speakers.md)). Sonos is always played over UPnP.

CrateDeck can send the master to AirPlay speakers on its own (`crates/airplay`,
an AirPlay 1 / RAOP sender). It does not depend on the operating system's
AirPlay, so it works the same on Windows, macOS and Linux.

## Use case

Automix and parties: the music plays in the room, the DJ keeps the headphones.
AirPlay buffers about **2 seconds**, so the speakers play later than the
headphones. CrateDeck never delays the headphones; the top bar shows
`AirPlay: 2 speakers · about 2.1 s delay`. Track titles on the speakers are sent
after the same delay. Recording and broadcast are not changed by AirPlay.

Not suitable for beat matching by ear on the speakers: use the headphones for that.

## Setting up

*Settings → Audio → AirPlay*: tick one or more speakers. Several speakers share
one time base and play in sync; each has its own volume.

* **Output:** *in addition to the sound card* or *AirPlay only* (the sound card
  then carries only the headphones).
* **Target delay** (default 2 s, 0.5–5 s): larger is more stable on Wi-Fi. A
  speaker's own minimum is respected; the shown delay is the larger value.
* **No sound card:** tick *Use no audio device* and apply; the engine runs on
  a timer and AirPlay is the only output.
* **Password:** speakers with a password ask once; it is stored in the system
  keyring.
* If a speaker drops out, a note appears in the status line and CrateDeck keeps
  trying again (1, 2, 5, 10, 30 s).

## Supported devices

| Kind | Status |
|------|--------|
| AirPlay 1 / RAOP (shairport-sync, AirPort Express, many AV receivers) | supported (ALAC or PCM, encrypted or not, password) |
| AirPlay 2 only (HomePod, newer Apple TV, many newer TVs) | detected and marked "not supported (AirPlay 2 only)" |

A `Sender` trait in the crate leaves room for an AirPlay 2 sender later.

**Tested devices:** so far only against the test receiver built into the
crate's tests (encryption, password, resend, two speakers, reconnect). No real
speaker has been tried yet; please report results and they will be listed here.

## Network

* Discovery uses mDNS (`_raop._tcp`, UDP 5353 multicast). Speakers must be in
  the same network segment; guest Wi-Fi and "client isolation" block it.
* Audio and timing use UDP on random ports, the session uses TCP port 7000 (or
  what the speaker announces). Allow CrateDeck in the firewall.
* **Windows:** the first start shows the Windows Defender Firewall prompt; allow
  *private networks*.

## Testing with shairport-sync

```
shairport-sync -a Test -o stdout > /dev/null     # or -o pipe / alsa
```

Start it on a Linux machine in the same network (or Docker with host
networking), tick "Test" in CrateDeck and play. Optional CI job: run
shairport-sync in a container with `-o pipe`, start the sender example against
it and check that the pipe receives non-silent audio. This is not set up in CI
yet; the sender is covered there by the built-in test receiver
(`cargo test -p airplay`).

## MCP

`list_airplay_devices`, `set_airplay_outputs`; `get_status` includes AirPlay
fields (speakers, state, delay).
