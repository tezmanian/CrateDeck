//! Missing or vanishing audio devices never take the application down.

use core_audio::{AudioConfig, Engine};

#[test]
fn start_without_the_configured_device_keeps_running() {
    let cfg = AudioConfig {
        device: Some("CrateDeck test device that does not exist".into()),
        ..Default::default()
    };
    // Falls back to the default device or to the silent output.
    let mut e = Engine::start(&cfg, false);
    assert!(e.output().is_some(), "some output runs");
    e.maintenance();
    assert!(!e.device_lost());
    // Silent mode always works (no device at all).
    let mut e = Engine::start(&cfg, true);
    assert!(e.output().is_some_and(|o| o.is_null()));
    e.maintenance();
    assert!(!e.device_lost());
}

#[test]
fn a_lost_device_is_reported_and_a_restart_clears_it() {
    let cfg = AudioConfig::default();
    let mut e = Engine::start(&cfg, true);
    // What the driver's error callback does when the device is unplugged.
    e.shared.master.device_lost.set(true);
    e.maintenance();
    assert!(e.device_lost());
    // "Reconnect" (here: silent output, as on machines without a device).
    let _ = e.restart(&cfg, true);
    e.maintenance();
    assert!(!e.device_lost());
}
