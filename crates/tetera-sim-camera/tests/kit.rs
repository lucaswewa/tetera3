//! Through the test kit (P1.16), the workspace's own server on the simulated instrument with
//! the simulated light, `sim-light` (P3.13): the `illumination` Thing switches it, and the
//! camera images in it. In real time, on the devices' own clock: every wait is for a
//! condition, the kit's net only catching what would otherwise hang.

use serde_json::{Value, json};
use tetera_client::Thing;
use tetera_client::mjpeg::Frames;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// A JPEG frame's mean, over its pixels and their channels, from 0 to 255.
fn mean(jpeg: &[u8]) -> f64 {
    let decoded = tetera_jpeg::decode(jpeg, 1 << 26).unwrap();
    let samples = decoded.samples();
    samples.iter().map(|s| f64::from(*s)).sum::<f64>() / samples.len() as f64
}

/// The next frame `frames` gives whose mean `seen` takes: its mean.
async fn until_seen(frames: &mut Frames, what: &str, seen: impl Fn(f64) -> bool) -> f64 {
    let looking = async {
        loop {
            let frame = frames.next().await.unwrap().expect("the stream goes on");
            let m = mean(&frame);
            if seen(m) {
                return m;
            }
        }
    };
    wait::within(what, NET, looking).await.unwrap()
}

/// The means of the next `n` frames `frames` gives.
async fn next(frames: &mut Frames, n: usize) -> Vec<f64> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(until_seen(frames, "a frame", |_| true).await);
    }
    out
}

/// The live view's frames, a frame or two in, so that the stream has settled.
async fn settled(preview: &Thing) -> Frames {
    let mut frames = preview.mjpeg("lores_mjpeg_stream").await.unwrap();
    next(&mut frames, 2).await;
    frames
}

/// A server on the simulated instrument named `name`, with the simulated light if `lit`.
async fn instrument(name: &str, lit: bool) -> Server {
    let builder = Server::builder().named(name).simulated();
    let builder = if lit {
        builder.illumination("sim-light")
    } else {
        builder
    };
    builder.start_async().await.unwrap()
}

/// How `illumination`'s channels are set, as its `light` says.
async fn light(illumination: &Thing) -> Value {
    illumination.read("light").await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_illumination_thing_switches_the_simulated_light_and_the_frames_follow() {
    let (server, without) = (
        instrument("lit", true).await,
        instrument("unlit", false).await,
    );
    let illumination = server.client().thing("illumination").await.unwrap();
    let set = |on: bool, level: f64| json!([{"channel": "transmitted", "on": on, "level": level, "colour_temperature_k": null}]);
    assert_eq!(light(&illumination).await, set(true, 1.0), "on, at full");
    assert!(illumination.read::<bool>("led_on").await.unwrap());
    let caps: Value = illumination.read("capabilities").await.unwrap();
    assert_eq!(caps["channels"][0]["name"], "transmitted");
    assert_eq!(caps["channels"][0]["dimmable"], true);
    let e = without.client().thing("illumination").await.unwrap_err();
    assert_eq!(e.status(), Some(404), "no light, no illumination: {e}");

    // At full, the frames are as a server's without it, within their noise: the light
    // changes nothing until it is changed (to the bit, the crate's own tests show).
    let mut frames = settled(&server.client().thing("preview").await.unwrap()).await;
    let mut theirs = settled(&without.client().thing("preview").await.unwrap()).await;
    let average = |v: Vec<f64>| v.iter().sum::<f64>() / v.len() as f64;
    let lit = average(next(&mut frames, 5).await);
    let unlit = average(next(&mut theirs, 5).await);
    assert!(
        (lit - unlit).abs() < 0.05,
        "{lit} with the light, {unlit} without"
    );

    // Off, the frames go dark, and stay so; at half, they are between; at full, as before.
    let off: bool = (illumination.run("set_led", json!({"led_on": false})).await).unwrap();
    assert!(!off);
    assert_eq!(
        light(&illumination).await,
        set(false, 1.0),
        "off keeps its level"
    );
    let dark = until_seen(&mut frames, "a dark frame", |m| m < lit / 2.0).await;
    for m in next(&mut frames, 3).await {
        assert!((m - dark).abs() < 0.5, "{m} after {dark}");
    }
    let half = json!({"led_on": true, "level": 0.5});
    assert!((illumination.run::<bool>("set_led", half).await).unwrap());
    assert_eq!(light(&illumination).await, set(true, 0.5));
    let dim = until_seen(&mut frames, "a dimmer frame", |m| m > dark + 5.0).await;
    assert!(dim < lit - 5.0, "{dim} at half, {lit} at full");
    let full = json!({"led_on": true, "level": 1.0});
    assert!((illumination.run::<bool>("set_led", full).await).unwrap());
    until_seen(&mut frames, "a frame at full", |m| (m - lit).abs() < 0.05).await;
}
