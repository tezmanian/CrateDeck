# Live input, microphone and absolute timecode

This page covers three things that share one audio input stream
(*Settings → Timecode*, "Read timecode" on):

1. a **live input as a deck** (a turntable with a normal record, a CDJ, a synthesizer …),
2. the **microphone channel** with talkover,
3. the **absolute mode** of timecode vinyl (needle position = track position).

Everything described here only works with an input device. Without one the LIVE button, the
MIC button and the live settings are greyed out.

## Live input as a deck

* *Settings → Timecode*: choose the device and, per deck, the stereo input pair. The same
  pair is used for timecode **or** for the live signal – the buttons at the deck decide:
  **VINYL** (timecode), **LIVE** (live signal), neither (track from the library).
* A live deck shows **LIVE**, the tempo found by the beat tracker, four beat dots (the current
  beat), the input delay in ms, a rolling waveform of the last ≈ 8 s, the input level with a
  clip indicator and an input gain (−12 … +24 dB). There is no seeking, no cue, no loop, no
  keylock and no stems.
* The signal goes through the normal channel strip: gain, EQ (all three models), filter,
  channel effect, effect units, channel fader, crossfader and **PFL**.
* **Beat tracker:** runs on its own thread (never in the audio callback). It builds an onset
  envelope (1 ms steps) and looks at the last ≈ 6 s: a coarse search over 70–180 BPM and every
  phase, then a straight-line fit through the beats found, which gives the tempo to a few
  hundredths of a BPM. Tests: a 124 BPM click track is recognised within 4 s to ±0.1 BPM, a
  change from 124 to 130 BPM is followed once the old tempo has left the window (≈ 6 s).
  Noise and silence give no tempo.
* **Sync:** the live deck can be the **sync master** (button *SYNC MASTER*): track decks,
  MIDI Clock and Link follow its tempo. Nothing can make the live deck follow – its tempo is
  what the music does. The engine gets the live tempo as a constant beat grid; it is resent
  only when the tempo moves by more than 0.03 BPM or the phase by more than 4 ms.
* **Delay:** the live signal waits two audio blocks in a small buffer (the delay is shown at the
  deck). **Monitor direkt** shortens this to half a block – less delay, but a dropout is more
  likely on a loaded machine. The driver's own input latency comes on top. If the input and
  output devices run at different sample rates the signal is resampled (linear).
* **Sandbox:** live decks and the microphone stay on the master while the sandbox is on. The real core reads the
  inputs once per block; the sandbox core gets a copy of the block and the headphones hear it there.
* **Recording and broadcast** take the live deck (and the microphone) from the master, like
  every other deck.

## Microphone

* *Settings → Timecode → Live input and microphone*: choose the **microphone input** (a mono
  channel of the same device). The **MIC** button in the mixer (next to the channel-effect bar)
  switches it to the master, **TALK** switches talkover.
* Level (−20 … +30 dB), two-band EQ (bass below ≈ 250 Hz, treble above ≈ 3 kHz, ±12 dB), a
  clip warning, and the option to keep the microphone **out of the headphones**.
* **Talkover:** while the microphone is louder than the *threshold*, the music (all decks and
  the sampler, not the microphone) is lowered by the *reduction* (dB). *Attack* and *release*
  set how fast; the level detector reacts instantly and lets go over 80 ms, so the gaps between
  words do not make the music pump. The display shows how far the music is lowered right now.
* The microphone is added to the master bus before the master volume and the limiter, so the
  recording and the broadcast contain it.

## Absolute timecode

Relative mode (the default) follows the platter's movement. In **absolute mode** the deck is
put where the needle is on the record: dropping the needle at 2:30 jumps the track to 2:30.

* Per deck, **Absolute / Relative / Internal** (*Settings → Timecode → Mode per deck*), switchable
  at any time. Absolute → relative never moves the deck. *Internal* ignores the record and
  plays normally.
* Formats: 1 kHz (Serato-compatible), 2 kHz (Traktor-compatible, **MK1** and **MK2** – they differ
  in the start value of the code), 1.3 kHz (MixVibes-compatible).
* **How it works** (own decoder, no code taken from other projects): every carrier cycle carries
  one bit as a high or low amplitude. The bits come from a linear feedback shift register, so
  any run of 20 (Serato, MixVibes) or 23 (Traktor) bits occurs once on the record. The decoder
  reads the amplitude in the middle of each cycle, shifts the bits into a window (forwards or
  backwards) and looks the window up in a table built once at start (not in the audio thread).
  A position counts as valid after **four** consecutive windows that follow each other; short
  disturbances are bridged by counting cycles, a loss of signal (needle lifted) drops the
  state at once and the position is read again after the drop – about 25–30 cycles
  (25–30 ms at 1 kHz). When no valid position is available the deck simply stays in
  relative behaviour.
* **Accuracy:** one carrier cycle (1 ms at 1 kHz, 0.5 ms at 2 kHz). The deck follows the record
  position as soon as it differs by more than 40 ms; in between the relative speed carries it,
  so there are no clicks.
* **Record end:** from 30 s before the lead-out the panel shows *Record end in n s* (red); at
  the lead-out the deck switches to relative mode by itself and says so.
* **Display:** the position on the record, a quality bar, and an X/Y scope of the carrier (a
  round circle means a good stereo signal; an ellipse or a line points to a wrong cartridge
  setting, a phono/line switch or a mono cable).
* **Where the numbers come from:** the register width, start value, feedback taps, length and
  carrier frequency of each format are taken from the publicly documented descriptions of
  these control records (the xwax project's timecode notes and Mixxx's vinyl-control
  documentation) – facts about the signal, not code. The generator-based tests prove that the
  decoder agrees with *these numbers*; whether a particular real record matches (and where on
  the carrier cycle the amplitude step sits) can only be checked with the real vinyl – see
  `docs/QA.md`.

### Tests (no hardware)

* A generator produces each format at a known position, also backwards, with noise (3 %),
  with ±10 % speed, after a needle lift, after turning around and with bursts of noise.
  The decoder finds the position within 100 ms to ±1 cycle and shows no false jump.
* Each format's register has no repeats on the whole record (otherwise a window would be
  ambiguous).
* The beat tracker, the talkover envelope, the microphone EQ and the live buffer (including
  resampling and recovery from a stall) have their own tests, and the real-time allocation test
  runs a live deck, the microphone with talkover and the absolute decoder with an allocation
  counter on both the audio callback and the input callback.

### What was not tested

Only Windows was built and tested, and no real hardware: no real control record, no real
turntable, no real microphone or audio interface. See the checklist in `docs/QA.md`
(sections 10a and 10b).
