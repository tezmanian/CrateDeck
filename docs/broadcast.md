# Live broadcast (Icecast / Shoutcast)

CrateDeck sends the master mix to an Icecast 2 or Shoutcast server while you
play. The audio comes from the same *master tap* as recording, so both can run
at once; the encoder and the network run on their own thread and never touch
the audio callback.

## Set up

*Settings → Streaming* (German: *Streaming*; the Go live part), **+ New** profile:

| Field | Icecast 2 | Shoutcast v1 |
|---|---|---|
| Address / port | server and listener port (usually 8000) | server and **listener port**; CrateDeck connects to port + 1 as sources do |
| Mountpoint | e.g. `/live` | – |
| User | usually `source` | – |
| Password | source password | broadcast password |
| TLS | for Icecast behind HTTPS (system certificates, e.g. Let's Encrypt) | – |
| Format | Ogg Opus (recommended) or MP3 | MP3 |

*Test connection* logs in and disconnects. The password is stored only in the
system keyring (Windows Credential Manager, macOS Keychain, Secret Service on
Linux). Without a keyring it is kept until you quit and asked again next time.

**Shoutcast v2:** supported through its v1 legacy mode (`legacy mode` /
`adminpassword` enabled on the server). Native v2 with stream IDs is not
implemented yet.

## Going on air

The **ON AIR** button next to REC starts and stops with the selected profile
(right-click chooses another). It shows connecting, on air with duration,
reconnecting or the error; the tooltip has bitrate, dropped audio and the
current title. *Record while broadcasting* starts a recording with it.

If the connection breaks, CrateDeck tries again after 1, 2, 5, 10 and then
every 30 s. Playing, recording and everything else continue normally. A wrong
password or an unsupported format is not retried.

If the network is slower than the stream, the oldest audio is dropped (shown
as *Dropouts*); nothing else is held up.

## Formats and bitrates

| Format | Bitrates (kbit/s) | Sample rate |
|---|---|---|
| Ogg Opus | 64, 96, 128 (default), 160, 192, 256 | 48 kHz (Opus codes stereo music at 48 kHz) |
| MP3 (LAME, CBR) | 128, 160, 192, 256, 320 | 44.1 or 48 kHz |

The engine rate is converted with `rubato` if needed. 128 kbit/s Opus is
already very good; 192 kbit/s or more for MP3.

## Titles

The title is the track that is **actually heard on the master**: the loudest
deck after channel fader, crossfader and master volume, and it must lead for
10 s (cuts and cueing do not change it). Automix changes it at once. The
format is set with `{artist}` and `{title}` (default `{artist} – {title}`).

* MP3: sent through the admin interface (`/admin/metadata?mode=updinfo` on
  Icecast, `/admin.cgi` on Shoutcast) with the source password.
* Ogg Opus: written into the stream as a new chained Ogg stream with a
  comment header, exactly at its place in the audio.

## Setting up a test server

Icecast on Linux:

```sh
sudo apt install icecast2          # asks for the source and admin passwords
# or: docker run -p 8000:8000 -e ICECAST_SOURCE_PASSWORD=hackme moul/icecast
```

Profile: address of the server, port 8000, mount `/live`, user `source`.
Listen with VLC: *Open network stream* → `http://server:8000/live`.
`http://server:8000/status-json.xsl` shows the current title.

## Troubleshooting

| Message | Cause |
|---|---|
| Wrong password or user | check the source password (not the admin password) |
| Mountpoint is in use | another source sends there, or a stale one has not timed out yet |
| The server does not support the format | old Icecast without Ogg Opus → use MP3 |
| Too many sources | the server's `<sources>` limit |
| Network: … timed out | firewall; Shoutcast needs port + 1 open too |
| No title on Ogg | some players only show it when the chained stream starts |
