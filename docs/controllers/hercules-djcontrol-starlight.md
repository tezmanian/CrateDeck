# Hercules DJControl Starlight

**Status:** CrateDeck recognises the Starlight by its port name and loads
its mapping (`mappings/hercules-djcontrol-starlight.toml`). The MIDI note and
CC numbers are **not filled in yet** – they were not available for checking
with a real device, and CrateDeck never guesses them. Instead the mapping
contains the list of controls for **guided learning**: *Settings → MIDI →
Guided learning …* asks for one control after the other, takes the numbers
from the device and checks each light with you. That takes about five
minutes once; the result is saved as your own mapping and loads
automatically from then on. Please share it (see `docs/mappings.md`) so it
can be bundled for everybody.

## Controls

| Control | Normal | With SHIFT |
|---|---|---|
| PLAY | play / pause (light: playing, blinks while paused) | – |
| CUE | CDJ cue (light: on the cue point, blinks elsewhere while paused) | – |
| SYNC | sync on/off | keylock on/off (CrateDeck has no separate sync master button) |
| Headphone button | PFL (pre-listen) on/off | – |
| Volume fader | channel volume (soft takeover) | – |
| Pitch fader | tempo (soft takeover; 14 bit if the device sends it) | – |
| BASS | EQ low (soft takeover) | – |
| FILTER | filter / channel effect (soft takeover) | – |
| Jog wheel, top touched | scratch | – |
| Jog wheel, edge / not touched | pitch bend | – |
| Pad mode buttons | HOT CUE, LOOP, FX, SAMPLER of CrateDeck | – |
| Pads 1–4 | as the pad mode: hot cue set/jump, auto loop 1/2/4/8 beats, slip/reverse/censor/brake, sampler slot | delete the hot cue (HOT CUE mode) |
| LOAD (if present) | load the selected track onto this side | – |
| Browser encoder | move in the library | – |
| Crossfader | crossfader (soft takeover) | – |
| MASTER volume | **handled by the device's sound card** – learned as `ignore`, CrateDeck does not touch it | – |
| Headphone volume | **handled by the device's sound card** – `ignore` | – |

Loops halve/double: the Starlight has no dedicated buttons for them; in LOOP
mode the pads choose 1, 2, 4 or 8 beats directly.

Background light (RGB under the jog wheels): it is not known whether it can
be switched over MIDI, so CrateDeck offers no setting for it.

Jog wheel feel: one full turn moves like half a turn of a 33 rpm record
(`secs_per_rev = 0.9`); *Settings → MIDI → Jog* adjusts resolution and feel.

## Audio

The Starlight has a built-in sound card with a master output (speakers) and
a headphone jack. When CrateDeck recognises the controller it **asks** whether
to use it: master on channels 1/2, headphones on 3/4. Nothing changes
without your confirmation. This channel layout is not checked with the
device yet – if the master comes out of the headphones, swap the channels in
*Settings → Audio*. Master and headphone volume are knobs on the device
itself.

The library preview plays on the headphones only; without a headphone
output it shows "No headphone output set".
