//! The sender against the test receiver (local TCP and UDP): runs in CI
//! without a real speaker.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use airplay::testrx::{TestConfig, TestReceiver};
use airplay::txt::Codec;
use airplay::{DeviceSpec, DeviceState, Error, Output, OutputConfig, PcmBlock, PcmSource};
use crossbeam_channel::Receiver;

/// A 440 Hz tone (left) and 880 Hz (right) at 48 kHz, delivered in real
/// time in blocks of 10 ms until dropped.
struct Tone {
    rx: Receiver<PcmBlock>,
}

struct Feed {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn tone() -> (Box<dyn PcmSource>, Feed) {
    let (tx, rx) = crossbeam_channel::bounded(1000);
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let thread = std::thread::spawn(move || {
        let start = Instant::now();
        let mut n = 0u64;
        while !s.load(Ordering::Relaxed) {
            let block: Vec<f32> = (0..480)
                .flat_map(|i| {
                    let t = (n + i) as f32 / 48_000.0;
                    [
                        0.5 * (std::f32::consts::TAU * 440.0 * t).sin(),
                        0.25 * (std::f32::consts::TAU * 880.0 * t).sin(),
                    ]
                })
                .collect();
            n += 480;
            let _ = tx.try_send(PcmBlock {
                rate: 48_000,
                samples: block,
            });
            let due = start + Duration::from_secs_f64(n as f64 / 48_000.0);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
    });
    (
        Box::new(Tone { rx }),
        Feed {
            stop,
            thread: Some(thread),
        },
    )
}

impl PcmSource for Tone {
    fn recv(&mut self, wait: Duration) -> Option<PcmBlock> {
        self.rx.recv_timeout(wait).ok()
    }

    fn queued_frames(&self) -> usize {
        self.rx.len() * 480
    }
}

fn spec(r: &TestReceiver, password: Option<&str>, volume: f32) -> DeviceSpec {
    DeviceSpec {
        info: r.device_info(),
        password: password.map(str::to_string),
        volume,
    }
}

fn config(r: &TestReceiver) -> OutputConfig {
    OutputConfig {
        latency_secs: 0.5,
        receiver_key: Some(r.public_key()),
    }
}

fn quick() -> TestConfig {
    TestConfig {
        audio_latency: 22_050,
        ..Default::default()
    }
}

fn wait(cond: impl Fn() -> bool, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

/// Frequency of the left channel by rising zero crossings (Hz at 44.1 kHz).
fn left_frequency(pcm: &[i16]) -> f64 {
    let left: Vec<i16> = pcm.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
    let crossings = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    crossings as f64 * 44_100.0 / left.len().max(1) as f64
}

fn rms(pcm: &[i16], ch: usize) -> f64 {
    let v: Vec<f64> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[ch] as f64 / 32_768.0)
        .collect();
    (v.iter().map(|x| x * x).sum::<f64>() / v.len().max(1) as f64).sqrt()
}

#[test]
fn encrypted_alac_arrives_in_the_right_order_with_the_right_signal() {
    let rx = TestReceiver::start(quick());
    let (src, _feed) = tone();
    let out = Output::start(src, config(&rx));
    out.set_devices(vec![spec(&rx, None, 0.5)]);
    assert!(
        wait(|| rx.snapshot().pcm.len() > 2 * 44_100 * 2 / 2, 15),
        "audio arrives"
    );
    assert!(wait(
        || rx.snapshot().syncs.len() >= 2 && rx.snapshot().timing_replies >= 1,
        10
    ));
    let r = rx.snapshot();
    // The requests of a RAOP session, in order; volume as SET_PARAMETER.
    assert_eq!(
        &r.methods[..5],
        ["OPTIONS", "ANNOUNCE", "SETUP", "RECORD", "SET_PARAMETER"]
    );
    assert_eq!(r.codec, "AppleLossless");
    assert!(r.key_ok, "the AES key came through RSA");
    assert!(r.first_marker);
    assert_eq!(r.volumes[0], -15.0);
    // The signal: 440 Hz, level as sent (0.5 peak → 0.354 rms), stereo balance.
    let pcm = &r.pcm[2 * 44_100 / 5..];
    let f = left_frequency(pcm);
    assert!((f - 440.0).abs() < 3.0, "frequency {f}");
    assert!(
        (rms(pcm, 0) - 0.354).abs() < 0.02,
        "left level {}",
        rms(pcm, 0)
    );
    assert!(
        (rms(pcm, 1) - 0.177).abs() < 0.02,
        "right level {}",
        rms(pcm, 1)
    );
    // Sync packets carry what is audible now and what is sent now.
    let (audible, _, sent) = r.syncs[1];
    assert_eq!(sent.wrapping_sub(audible), (0.5 * 44_100.0) as u32);
    assert_eq!(out.status()[0].state, DeviceState::Playing);
    assert!(out.delay_secs() > 0.5);
}

#[test]
fn unencrypted_pcm_speakers_work_too() {
    let rx = TestReceiver::start(TestConfig {
        encrypt: false,
        codec: Codec::Pcm,
        ..quick()
    });
    let (src, _feed) = tone();
    let out = Output::start(src, config(&rx));
    out.set_devices(vec![spec(&rx, None, 1.0)]);
    assert!(wait(|| rx.snapshot().pcm.len() > 44_100, 15));
    let r = rx.snapshot();
    assert_eq!(r.codec, "L16");
    assert!(r.key_ok, "no key was sent");
    assert!((left_frequency(&r.pcm[8_000..]) - 440.0).abs() < 3.0);
}

#[test]
fn a_password_is_answered_with_digest_and_a_wrong_one_is_reported() {
    let rx = TestReceiver::start(TestConfig {
        password: Some("secret".into()),
        ..quick()
    });
    let (src, _feed) = tone();
    let out = Output::start(src, config(&rx));
    out.set_devices(vec![spec(&rx, Some("secret"), 1.0)]);
    assert!(wait(|| rx.snapshot().pcm.len() > 20_000, 15));
    assert!(rx.snapshot().challenges >= 1);
    drop(out);
    // Wrong password: no retry loop, a clear state.
    let rx2 = TestReceiver::start(TestConfig {
        password: Some("secret".into()),
        ..quick()
    });
    let (src2, _f2) = tone();
    let out2 = Output::start(src2, config(&rx2));
    out2.set_devices(vec![spec(&rx2, Some("nope"), 1.0)]);
    assert!(wait(
        || matches!(out2.status()[0].state, DeviceState::Failed(_)),
        15
    ));
    assert_eq!(out2.status()[0].state, DeviceState::Failed(Error::Password));
    assert!(rx2.snapshot().pcm.is_empty());
}

#[test]
fn a_busy_speaker_is_reported_and_retried() {
    let rx = TestReceiver::start(TestConfig {
        busy: true,
        ..quick()
    });
    let (src, _feed) = tone();
    let out = Output::start(src, config(&rx));
    out.set_devices(vec![spec(&rx, None, 1.0)]);
    assert!(wait(
        || matches!(&out.status()[0].state, DeviceState::Retrying { reason, .. } if *reason == Error::Busy),
        15
    ));
}

#[test]
fn a_cut_connection_is_reconnected_and_the_stream_goes_on() {
    let rx = TestReceiver::start(TestConfig {
        cut_after_packets: Some(120),
        ..quick()
    });
    let (src, _feed) = tone();
    let out = Output::start(src, config(&rx));
    out.set_devices(vec![spec(&rx, None, 1.0)]);
    assert!(wait(|| rx.snapshot().sessions >= 2, 30), "a second session");
    let before = rx.snapshot().pcm.len();
    assert!(
        wait(|| rx.snapshot().pcm.len() > before + 44_100, 20),
        "audio again"
    );
    assert_eq!(out.status()[0].state, DeviceState::Playing);
}

#[test]
fn a_lost_packet_is_sent_again_on_request() {
    let rx = TestReceiver::start(TestConfig {
        lose_packet_index: Some(30),
        ..quick()
    });
    let (src, _feed) = tone();
    let out = Output::start(src, config(&rx));
    out.set_devices(vec![spec(&rx, None, 1.0)]);
    assert!(wait(|| rx.snapshot().resends >= 1, 15), "the resend came");
    assert!(wait(|| rx.snapshot().pcm.len() > 3 * 44_100, 15));
    let r = rx.snapshot();
    // No gap: all packets are in the signal (352 frames each).
    assert_eq!(r.pcm.len() % (352 * 2), 0);
    let f = left_frequency(&r.pcm[8_000..]);
    assert!((f - 440.0).abs() < 3.0, "a gap would disturb the tone: {f}");
}

#[test]
fn two_speakers_play_the_same_stream_and_volume_and_metadata_are_separate() {
    // One output, one AES key for both: the first speaker is encrypted (its
    // RSA key is used), the second takes the stream unencrypted.
    let a = TestReceiver::start(quick());
    let b = TestReceiver::start(TestConfig {
        encrypt: false,
        ..quick()
    });
    let (src, _feed) = tone();
    let out = Output::start(src, config(&a));
    out.set_devices(vec![spec(&a, None, 0.2), spec(&b, None, 0.9)]);
    let both = wait(
        || a.snapshot().pcm.len() > 44_100 && b.snapshot().pcm.len() > 44_100,
        20,
    );
    assert!(
        both,
        "a: {} samples {:?}, b: {} samples {:?}; {:?}",
        a.snapshot().pcm.len(),
        a.snapshot().methods,
        b.snapshot().pcm.len(),
        b.snapshot().methods,
        out.status()
    );
    let (ra, rb) = (a.snapshot(), b.snapshot());
    assert!((left_frequency(&ra.pcm[8_000..]) - 440.0).abs() < 3.0);
    assert!((left_frequency(&rb.pcm[8_000..]) - 440.0).abs() < 3.0);
    // Own volume per speaker.
    assert!(ra.volumes[0] < rb.volumes[0]);
    // One time base: the same RTP/NTP relation in the sync packets.
    let rel = |s: &[(u32, u64, u32)]| s.iter().map(|x| (x.2, x.1)).next().unwrap_or((0, 0));
    let (ta, na) = rel(&ra.syncs);
    let (tb, nb) = rel(&rb.syncs);
    let drift = (na as i128 - nb as i128) as f64 / 4_294_967_296.0
        - (ta as i64 - tb as i64) as f64 / 44_100.0;
    assert!(drift.abs() < 0.2, "same clock on both speakers: {drift}");
    // Volume change reaches one speaker only; track info shows up after the delay.
    out.set_devices(vec![spec(&a, None, 0.7), spec(&b, None, 0.9)]);
    out.send_metadata("Sunrise", "Ann", "LP");
    assert!(wait(|| a.snapshot().volumes.len() >= 2, 10));
    assert_eq!(b.snapshot().volumes.len(), 1);
    assert!(wait(
        || !a.snapshot().metadata.is_empty() && !b.snapshot().metadata.is_empty(),
        10
    ));
    assert_eq!(
        a.snapshot().metadata[0],
        ("Sunrise".into(), "Ann".into(), "LP".into())
    );
    // Taking one speaker away leaves the other playing.
    out.set_devices(vec![spec(&b, None, 0.9)]);
    let n = b.snapshot().pcm.len();
    assert!(wait(|| b.snapshot().pcm.len() > n + 20_000, 10));
    assert!(wait(
        || a.snapshot().methods.contains(&"TEARDOWN".to_string()),
        10
    ));
}
