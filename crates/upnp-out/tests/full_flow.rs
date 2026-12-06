//! The whole path against the test renderer (a pretend Sonos): search over
//! loopback → description → stream server → `SetAVTransportURI` → `Play` →
//! the renderer fetches the stream → titles, volume, groups → `Stop`.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use upnp_out::device::Kind;
use upnp_out::discovery::{self, Config};
use upnp_out::renderer::{self, Transport};
use upnp_out::soap::Error;
use upnp_out::testrenderer::TestRenderer;
use upnp_out::{mp3, Hub, StreamServer};

fn find(r: &TestRenderer) -> upnp_out::Device {
    let cfg = Config {
        targets: vec![r.ssdp],
        interfaces: Some(vec![Ipv4Addr::LOCALHOST]),
        listen: Duration::from_millis(600),
        ..Default::default()
    };
    let mut devices = discovery::find(&cfg);
    assert_eq!(
        devices.len(),
        1,
        "one device although it answers twice: {devices:?}"
    );
    devices.remove(0)
}

/// Pushes silent MP3 frames (about 38 per second) until stopped.
fn feed(hub: Arc<Hub>, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let frame = mp3::silent_frame_320k();
        while !stop.load(Ordering::Relaxed) {
            hub.push(&frame);
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

fn wait_for(mut cond: impl FnMut() -> bool, what: &str) {
    for _ in 0..1000 {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("gave up waiting for {what}");
}

#[test]
fn a_sonos_plays_the_master_from_search_to_stop() {
    let tr = TestRenderer::start(Kind::Sonos, "Küche & Bad").unwrap();
    let dev = find(&tr);
    assert_eq!(dev.kind, Kind::Sonos);
    assert_eq!(dev.name, "Küche & Bad");
    assert!(dev.usable());
    assert_eq!(dev.via, Some(Ipv4Addr::LOCALHOST));

    let hub = Hub::new();
    hub.set_title("Artist – Track 1");
    let server = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub.clone()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let feeder = feed(hub.clone(), stop.clone());
    let url = server.url(dev.via.unwrap());

    renderer::play_stream(&dev, &url, "CrateDeck").unwrap();
    let seen = tr.seen();
    assert!(seen.uri.starts_with("x-rincon-mp3radio://"), "{}", seen.uri);
    assert!(seen.uri.ends_with("/stream.mp3"));
    assert!(
        seen.metadata.contains("<dc:title>CrateDeck</dc:title>"),
        "{}",
        seen.metadata
    );
    assert_eq!(seen.calls, ["SetAVTransportURI", "Play"]);

    // Data arrives, valid MP3, with the title in the ICY metadata.
    wait_for(|| tr.seen().audio.len() > 40_000, "audio at the renderer");
    hub.set_title("Artist – Track 2");
    wait_for(
        || tr.seen().titles.len() >= 2,
        "a title change at the renderer",
    );
    let s = tr.seen();
    assert_eq!(s.titles[0], "Artist – Track 1");
    assert_eq!(s.titles.last().unwrap(), "Artist – Track 2");
    let scan = mp3::scan(&s.audio);
    assert!(scan.frames > 30, "{scan:?}");
    assert_eq!(scan.breaks, 0, "a clean frame chain");
    assert_eq!(renderer::transport(&dev).unwrap(), Transport::Playing);

    // Volume and mute through RenderingControl.
    assert_eq!(renderer::volume(&dev).unwrap(), 20);
    renderer::set_volume(&dev, 35).unwrap();
    assert_eq!(renderer::volume(&dev).unwrap(), 35);
    assert_eq!(tr.seen().volume, 35);
    renderer::set_mute(&dev, true).unwrap();
    assert!(renderer::mute(&dev).unwrap());

    // Zone groups: this room is its own coordinator.
    let groups = renderer::zone_groups(&dev).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].coordinator, dev.uuid());
    assert_eq!(groups[0].label(), "Küche & Bad");

    renderer::stop(&dev).unwrap();
    assert_eq!(renderer::transport(&dev).unwrap(), Transport::Stopped);
    stop.store(true, Ordering::Relaxed);
    feeder.join().unwrap();
    server.stop();
}

#[test]
fn a_dlna_renderer_gets_the_plain_http_url() {
    let tr = TestRenderer::start(Kind::Renderer, "AV-Receiver").unwrap();
    let dev = find(&tr);
    assert_eq!(dev.kind, Kind::Renderer);
    let hub = Hub::new();
    let server = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub.clone()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let feeder = feed(hub, stop.clone());
    renderer::play_stream(&dev, &server.url(Ipv4Addr::LOCALHOST), "CrateDeck").unwrap();
    assert!(tr.seen().uri.starts_with("http://"));
    wait_for(|| tr.seen().audio.len() > 20_000, "audio at the renderer");
    assert_eq!(mp3::scan(&tr.seen().audio).breaks, 0);
    renderer::stop(&dev).unwrap();
    stop.store(true, Ordering::Relaxed);
    feeder.join().unwrap();
}

#[test]
fn a_refusal_comes_back_as_a_readable_message_and_a_dropped_stream_can_be_restarted() {
    let tr = TestRenderer::start(Kind::Sonos, "Wohnzimmer").unwrap();
    let dev = find(&tr);
    let hub = Hub::new();
    let server = StreamServer::start(Ipv4Addr::LOCALHOST, 0, hub.clone()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let feeder = feed(hub, stop.clone());
    let url = server.url(Ipv4Addr::LOCALHOST);

    tr.seen.lock().unwrap().fail_next_set_uri = Some(714);
    let e = renderer::play_stream(&dev, &url, "CrateDeck").unwrap_err();
    assert!(matches!(e, Error::Upnp { code: 714, .. }), "{e:?}");
    assert!(
        e.to_string().contains("Format wird nicht abgespielt"),
        "{e}"
    );

    renderer::play_stream(&dev, &url, "CrateDeck").unwrap();
    wait_for(
        || tr.seen().fetches == 1 && tr.seen().audio.len() > 10_000,
        "the first fetch",
    );
    // The connection drops (Wi-Fi): the speaker reports STOPPED, CrateDeck
    // sends Play again and the stream is fetched again.
    tr.drop_stream();
    assert_eq!(renderer::transport(&dev).unwrap(), Transport::Stopped);
    renderer::play(&dev).unwrap();
    wait_for(|| tr.seen().fetches == 2, "the second fetch");
    assert_eq!(renderer::transport(&dev).unwrap(), Transport::Playing);
    stop.store(true, Ordering::Relaxed);
    feeder.join().unwrap();
}

#[test]
fn nothing_answers_when_nobody_is_there() {
    // A target that does not answer: no device, no hang, no panic.
    let cfg = Config {
        targets: vec!["127.0.0.1:9".parse().unwrap()],
        interfaces: Some(vec![Ipv4Addr::LOCALHOST]),
        listen: Duration::from_millis(200),
        ..Default::default()
    };
    assert!(discovery::find(&cfg).is_empty());
}
