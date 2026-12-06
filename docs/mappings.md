# Controller mappings

A mapping tells CrateDeck what each knob, fader and button of a MIDI
controller does and which lights it switches. Mappings are TOML files.

* **Bundled:** `mappings/` in the repository and in every release package
  (also built into the app). Currently: `hercules-djcontrol-starlight.toml`,
  `pioneer-ddj-flx4.toml` (both marked `verified = false` until someone went
  through them with the device; the settings then ask for feedback).
* **Own:** `<config>/CrateDeck/midi/devices/*.toml` – an own mapping for a
  device has priority over the bundled one (*Settings → MIDI → Edit as own
  copy*).
* **MIDI learn:** `<config>/CrateDeck/midi/mapping.toml` – used for devices
  no mapping knows.

When a controller is plugged in (CrateDeck looks for ports every 2 s in the
background), the first mapping whose `devices` pattern matches the port name
is loaded: own mappings, then bundled ones, then MIDI learn. Unplugging lets
go without blocking; plugging in again reconnects.

Older mapping files load unchanged: every field below except `name`,
`bindings` and `outputs` is optional.

## File format

`format = 2` (written by CrateDeck since 0.6): **all channels in the file
count from 1 to 16**, inputs and LEDs, as in the makers' lists (status 0x91 =
channel 2). Files without `format` (version 1) are still read: inputs counted
from 0, LED outputs from 1. They are converted when loaded and written as
format 2 the next time they are saved. Inside the program channels are 0..15.

```toml
format = 2
name = "Hercules DJControl Starlight"
# Parts of the port name (case and punctuation do not matter). Windows,
# macOS and Linux name ports differently, so several patterns are allowed.
devices = ["DJControl Starlight"]
author = "…"
version = "1.0"
source = "where the numbers come from (manual, monitor recordings …)"

[jog]
ticks_per_rev = 512.0   # steps the wheel sends per turn
secs_per_rev = 1.8      # seconds of audio one turn moves while scratching

# Colour palette of the device (for coloured pads): CrateDeck picks the
# nearest colour by hue.
[[colors]]
rgb = "#ff0000"
value = 0x60

# Built-in sound card: CrateDeck offers this setup after asking.
[audio]
device = "DJControl Starlight"
master = [1, 2]
headphones = [3, 4]
verified = false

[[bindings]]
target = "side1.play"
mode = "Button"            # Button | Absolute | Relative
layer = "Shift"            # optional: only while Shift is held
soft_takeover = false      # optional, absolute controls (default true)
cc_lsb = 40                # optional: 14-bit control, low 7 bits on CC 40
ignore = true              # optional: the device handles it itself
encoding = "Offset64"      # optional, encoders: TwosComplement | Offset64 | SignBit
[bindings.key]
kind = "Note"              # Note | Cc | PitchBend
channel = 2                # 1..16 (format 2)
number = 7

[[outputs]]
state = "side1.play"
kind = "OnOff"             # OnOff | Value | Color
on = 127
off = 0
min = 0                    # Value: level 0..1 mapped onto min..max
max = 127
blink = true               # blink while waiting (paused, …)
layer = "Normal"           # a different meaning under Shift
[outputs.key]
kind = "Note"
channel = 2                # 1..16 as well
number = 7

# Optional: controls to learn one after the other with the real device
# (Settings → MIDI → Guided learning). The numbers then come from the device.
[[guide]]
label = "PLAY links"
label_en = "PLAY left"
target = "side1.play"
mode = "Button"
led = "side1.play"         # the light is checked after learning
optional = false
```

### Devices with their own Shift and pad modes

Many controllers do Shift and the pad modes themselves: with Shift held the
buttons send on other channels or notes, and every pad mode sends its own
notes. Both are plain bindings, no Shift state is needed. The device's Shift
button is still bound as `shift` (for the LEDs and so that pads know about
Shift – Shift + hot cue pad removes the cue).

```toml
follow_device_pad_mode = true       # the pad display follows the device

[[bindings]]
target = "side1.pad_1"
mode = "Button"
pad_mode = "loop"                   # the device is in this pad mode when it sends this note
[bindings.key]
kind = "Note"
channel = 6
number = 16
```

With `follow_device_pad_mode` the pad mode of the deck on screen switches to
the `pad_mode` of the pad pressed last, so screen and device show the same.

### Raw messages and base lighting

```toml
[[on_connect]]                      # sent when the controller is connected
data = "B0 7F 7F"                   # hex; SysEx F0 … F7 is allowed
[[on_connect]]
data = "90 24 00"
light = ["Level", "Off"]            # only with this base lighting (Settings → MIDI)
[[on_disconnect]]                   # sent when it is let go (quitting, other mapping)
data = "90 24 7F"
light = ["Level", "Off"]
[keep_alive]                        # repeated while connected
data = "F0 … F7"
every_secs = 2.0
```

An output with `base_light = true` (e.g. the lit base of the Starlight, state
`sideN.vu`, `kind = "Value"`) is only sent when the user chose *level*; with
*off* it stays dark; with *device* the device's own light show is left alone.
`verified = true` says the mapping was gone through with the real device.

### Mixxx mappings

*Settings → MIDI → Import Mixxx mapping …* reads a `*.midi.xml`, translates the
controls and LEDs it can (table in `crates/midi/src/mixxx/table.rs`) and shows
a **coverage report** before anything is taken over: how many entries work
natively, how many hang on a script, which Mixxx controls CrateDeck does not
know. The XML and its scripts are copied to `<config>/CrateDeck/midi/mixxx/<name>/`.
Imported mappings have the lowest priority (own, bundled, then imported) and are
marked "Community (Mixxx), untested". Mixxx is GPL-2.0-or-later; origin, author and
forum link stay in `source`. Controls with a script (jog wheels, Shift logic, LEDs
set by script) need the script layer, which is not connected yet – see
[controllers/mixxx-kompatibilitaet.md](controllers/mixxx-kompatibilitaet.md).

*Export as Mixxx mapping …* writes the simple parts (buttons, knobs, 14-bit,
soft takeover, LEDs) as Mixxx XML and the rest as a readable, commented script
next to it (Shift layer, jog scratch/bend, blinking and level LEDs, `on_connect`,
`on_disconnect`, `keep_alive`), both with a GPL-2.0-or-later header, after listing
what has no counterpart in Mixxx (pad modes other than hot cue, side switching,
colour LEDs, light choices …).
By exporting you agree to that licence for the file. `invert = true` on a
binding reads a control the other way round (Mixxx `invert`, `rot64inv`).

### Shift

A binding with the target `shift` is the Shift button (`shift.left` /
`shift.right` for one per side). While Shift is held a `layer = "Shift"`
binding of the control wins; without one the normal binding acts (pads then
get "Shift" – e.g. Shift + pad deletes a hot cue). A button pressed while
Shift was held is also released on the Shift layer, even if Shift was let go
first – so bend, censor or brake never hang.

### Soft takeover

Absolute controls (volume, EQ, pitch, filter, crossfader, FX) only act once
the hardware reaches the value in the software (±3 %) or crosses it – after a
side switch or when the value was changed on screen. Off per binding with
`soft_takeover = false`.

## Targets

| Target | Kind | What |
|---|---|---|
| `side1.*`, `side2.*` | | the deck the left/right side controls (A or C, B or D) |
| `deck1.*` … `deck4.*` | | a deck; deck 1/2 follow the side switch as before |
| `*.play`, `*.cue`, `*.sync`, `*.keylock`, `*.pfl` | Button | transport |
| `*.hotcue1` … `*.hotcue8` | Button | hot cue (fixed) |
| `*.autoloop`, `*.loop_halve`, `*.loop_double`, `*.loop_in`, `*.loop_out`, `*.reloop` | Button | loops |
| `*.jump_fwd`, `*.jump_back`, `*.bend_up`, `*.bend_down` | Button | jump, bend |
| `*.slip`, `*.reverse`, `*.censor`, `*.brake`, `*.spinback` | Button | performance |
| `*.stutter`, `*.to_start`, `*.sync_master` | Button | play from the cue point, back to the start, make this deck the sync master |
| `*.hotcue1_clear` … `*.hotcue8_clear` | Button | delete the hot cue |
| `*.beatloop_0.5`, `*.beatloop_4` … (1/32 … 64) | Button | auto-loop of that many beats (toggles) |
| `fxN.assign_deckM` | Button | effect unit N on/off for deck M |
| `fxN.effect1` … `fxN.effect3` | Button | CrateDeck has one effect per unit: slot 1 = Echo, 2 = Reverb, 3 = Flanger; switches the unit to it and on, again off |
| `fxN.next_effect` | Button | next effect of the unit |
| `library.sidebar_prev`, `library.sidebar_next` | Button | previous / next source of the library sidebar |
| `*.jog_touch` | Button | jog touch on = scratch |
| `*.load` | Button | load the selected track (also `load_to_side1/2`) |
| `sideN.pad_1` … `sideN.pad_8` | Button | pad as the pad mode of the side says |
| `sideN.pad_mode.hotcue` / `.loop` / `.fx` / `.sampler` / `.stems` / `.jump` / `.grid` / `.key` | Button | switch the pad mode |
| `*.volume`, `*.gain`, `*.eq_high`, `*.eq_mid`, `*.eq_low`, `*.filter`, `*.pitch`, `*.key_shift` | Absolute | channel |
| `*.stem_<vocals/drums/bass/melody>_volume` / `_filter` | Absolute | stems |
| `*.jog` | Relative | touched: scratch; else pitch bend |
| `*.jog_seek` | Relative | fast winding (four times the scratch speed, Shift + jog) |
| `*.jog_bend` | Relative | jog edge: always pitch bend |
| `mixer.crossfader`, `mixer.master`, `mixer.cue_mix`, `mixer.cue_volume` | Absolute | mixer |
| `fx1.wet`, `fx1.param`, `fx2.*` | Absolute | effect units |
| `fx1.on`, `fx2.on` | Button | effect on/off |
| `sampler.volume`, `sampler.filter` | Absolute | sampler |
| `sampler.slot1` … `sampler.slot16`, `sampler.stop_all` | Button | sampler |
| `library.browse` | Relative | browse the library |
| `library.up`, `library.down`, `library.search` | Button | library |
| `side.left`, `side.right` | Button | switch a side A↔C / B↔D |
| `shift`, `shift.left`, `shift.right` | Button | Shift |

All actions of *Settings → Keyboard* are also MIDI targets (their ids are
shown there).

## LED states

| State | Shows |
|---|---|
| `sideN.play` | playing; with `blink` blinking while paused with a track |
| `sideN.cue` | paused on the cue point; with `blink` blinking while paused elsewhere |
| `sideN.sync`, `sideN.pfl`, `sideN.loop_active`, `sideN.slip`, `sideN.keylock` | on/off |
| `sideN.hotcue_1` … `_8` | hot cue set (`Color`: in its colour) |
| `sideN.pad_1` … `_8` | the pad as the pad mode shows it (hot cue colour, loop, sampler slot, FX, stems) |
| `sideN.pad_<mode>_<k>` | pad k as the mode `<mode>` (`hotcue`, `loop`, `fx`, `sampler`, `jump`, `key` …) shows it, whatever mode is on screen – one LED per mode and pad for devices with their own pad modes |
| `sideN.pad_mode.<mode>` | this pad mode is selected |
| `sideN.vu` | level (`Value`) |
| `deck_is_c`, `deck_is_d` | the left/right side controls deck C/D |
| `sampler_1` … `sampler_16` | sampler slot playing (blinking: loaded) |
| `side1.deck1`, `side1.deck3`, `side2.deck2`, `side2.deck4` | side states of older mappings |

LEDs are only sent when they change (at most about 30 times per second per
LED), blinking LEDs share one phase, all LEDs are set on connecting and
switched off on quitting.

## Making a mapping

1. **MIDI monitor** (*Settings → MIDI → Monitor*): shows the last 200
   messages – time, type, channel, number, value – and what they did
   (or "not assigned").
2. **Guided learning** if the mapping has a `[[guide]]` list, otherwise
   MIDI learn per target.
3. Test every control; *Save recording* in the monitor while using each
   control once.
4. **Pull request** with the TOML in `mappings/` (name: `maker-model.toml`),
   the recording in `tests/midi/` and a photo or description of the device.
   Never guess note or CC numbers: what could not be checked is marked
   `# ungeprüft` / `# unverified`. Or open an issue with the template
   *Controller mapping*.

Recordings in `tests/midi/` run through their mapping in the tests
(`replayed_recording_drives_the_mapping`), so a mapping stays protected
without the device.
