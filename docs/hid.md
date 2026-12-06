# HID controllers

Some controllers do not speak MIDI but **HID**: the Native Instruments Traktor Kontrol series
(S2 MK1/MK2/MK3, S3, S4 MK2/MK3, Z1, F1, MX2), EKS Otus, older Hercules consoles, Pioneer CDJs in HID mode, a Wii
Remote or a DualShock. CrateDeck runs the **HID mappings of Mixxx** (`*.hid.xml` plus script) through the same script
layer as the MIDI mappings (`crates/mixxx-script`), so no device is built by hand.

| Part | Where |
|---|---|
| device search, one reader/writer thread per device, recordings, udev rules | `crates/hid-ctl` |
| HID interface for scripts (`incomingData`, `controller.send`, `sendOutputReport`, `sendFeatureReport`, `getInputReport`, `getFeatureReport`) | `crates/mixxx-script` |
| manager thread and the settings block | `src/hid_app.rs`, `src/ui/hid_ui.rs` (Settings → MIDI → HID controllers) |

Status: **built and tested on Windows with synthetic reports only – no real device was available.** All HID
mappings are "community, untested". Results of the trial run over the 18 mappings are in
`docs/controllers/mixxx-kompatibilitaet.md`.

## How it works

1. **Search:** every 2 seconds the system is asked for HID interfaces (hidapi: system HID on Windows and macOS,
   `hidraw` on Linux). A device is recognised by vendor id, product id, usage page, usage and interface number as the
   `*.hid.xml` names them (`<product protocol="hid" …/>`). Devices of a mapping that names none (the four old
   Hercules mappings) are chosen by hand in the settings.
2. **Mappings:** put the Mixxx `*.hid.xml` and its scripts into the folder `hid/` of the settings folder, or load
   them with *Settings → MIDI → Load mappings from Mixxx …* (they are found in the downloaded release too).
3. **Run:** the device gets its own reader/writer thread (reading with an 8 ms time limit, writing through a queue of
   1024 reports – a full queue drops the newest, never blocks); the mapping gets its own script thread. Input
   reports go to `Prefix.incomingData(data, length)` as a `Uint8Array` (report id first, like Mixxx); what the script
   sends goes to the queue. Unplug and replug works without a restart (a vanished device is noticed within 2 s).
4. **Nothing runs in the audio callback.**

Displays (the screens in some jog wheels) are **not supported**: QML screen files are ignored and reports of 256 bytes
or more (pictures) are dropped.

## Permissions

* **Windows:** nothing to do. Close Native Instruments' own software if it holds the device.
* **Linux:** hidraw nodes belong to root by default. Install the rules file:

  ```sh
  sudo cp 70-cratedeck-hid.rules /etc/udev/rules.d/
  sudo udevadm control --reload-rules && sudo udevadm trigger
  ```

  then unplug and replug the controller. The file is in the source tree (`packaging/linux/70-cratedeck-hid.rules`),
  in the tar.gz, in the AppImage (`usr/share/cratedeck/`) and is installed by `install.sh` to
  `share/cratedeck/`. Without rights the settings show "no permission" and this command. The file is made from the
  table in `crates/hid-ctl/src/hints.rs` (a test keeps both in step; regenerate with
  `cargo test -p hid-ctl write_rules -- --ignored`).
* **macOS:** the system may ask for **Input Monitoring** (System Settings → Privacy & Security). Allow CrateDeck and
  replug the device; the settings show a note when opening fails.

## Recordings (for people with a device)

*Settings → MIDI → HID controllers → "Record reports"* writes every input report with its time to
`hid-recordings/` in the settings folder (`.hidrec`, text, see `crates/hid-ctl/src/rec.rs`):

```text
# CrateDeck HID recording: time_ms  report bytes (hex)
# device: 17cc:1710 Traktor Kontrol S2 MK3
       0  01 00 00 00 00 40 …
      10  01 00 00 00 00 40 …
```

Attach the file to an issue. It becomes a test: `bridge::hid_tests::a_recording_plays_through_script_and_host`
plays a recording through script and host (the file `tests/hid/s2-mk3-synthetic.hidrec` is synthetic, made by the
test generator, not from a device). The checklist for the S2/S4 MK3 is in `docs/QA.md` (section 9c).

## Jog wheels

HID wheels deliver counters (the S2 MK3: a 10-bit position and a 22-bit time counter that overflow) and many reports
per second. The scripts calculate the speed themselves and set `scratch2`; the host turns this speed into whole jog
ticks once per millisecond (never more than one call per millisecond), so the movement stays even however many small
reports arrive. Tested with synthetic reports including overflow, backwards and very fast turning.

## Not done

* Displays (see above).
* `getInputReport` on request returns nothing: `hidapi` 2.6.7 (the newest release, checked) has no such call; the
  upstream repository has `get_input_report` on its main branch but has not released it. Used by: Traktor Kontrol
  S2 MK1, S3, S4 MK3, Z1 and MX2 (mostly to read the start state of the controls once). When a release has it,
  update the dependency and `Link::get`.
* The Hercules HID mappings carry no device ids in Mixxx: they are marked "choose by hand" in the list. Mixxx's
  own udev rules (`res/linux/mixxx-usb-uaccess.rules`) name only the vendor id `06f8` (Guillemot / Hercules), so
  our rules file opens that vendor as a whole; no public list of the product ids was found, none are invented.
* No real device was tried: LEDs, pads, jog feel and the permission hints are unverified.
