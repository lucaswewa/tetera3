//! Through the test kit (P1.16), the workspace's own server on the simulated instrument with
//! the simulated light, `sim-light` (P3.13): the `illumination` Thing switches it, and the
//! camera images in it; and P3.06's `dark` runs with it off and `flat` with it on, after
//! which the live view of an empty slide is even. In real time, on the devices' own clock:
//! every wait is for a condition, the kit's net only catching what would otherwise hang.

use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tetera_client::Thing;
use tetera_client::mjpeg::Frames;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// How long a workflow's run may take before the test fails rather than hangs: long, as P3.06's
/// own tests' net is, for a machine that builds while it tests. Never a measure: on the
/// defaults, each run draws dozens of the simulator's full frames on the CPU.
const RUN_NET: Duration = Duration::from_secs(300);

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

/// The live view's frames on its stream `stream`, a frame or two in, so that the stream has
/// settled: those before were made before it opened.
async fn settled_on(preview: &Thing, stream: &str) -> Frames {
    let mut frames = preview.mjpeg(stream).await.unwrap();
    next(&mut frames, 2).await;
    frames
}

/// The live view's frames, small, once its stream has settled.
async fn settled(preview: &Thing) -> Frames {
    settled_on(preview, "lores_mjpeg_stream").await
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
    let set = |on: bool, level: f64| {
        let channel = json!({"channel": "transmitted", "on": on, "level": level,
            "colour_temperature_k": null});
        json!([channel])
    };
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

/// A live view's green, as the JPEG `jpeg` shows it, each sample's sRGB taken back to the
/// light it shows: its mean, a share of full scale, and how uneven it is, the worst of its
/// 32-pixel cells' means against that mean, a share.
fn green(jpeg: &[u8]) -> (f64, f64) {
    let image = tetera_jpeg::decode(jpeg, 1 << 26).unwrap();
    assert_eq!(image.colour(), tetera_jpeg::Colour::Rgb);
    let (w, h) = (image.width() as usize, image.height() as usize);
    let samples = image.samples();
    let light = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let cell = 32;
    let mut cells = Vec::new();
    for cy in 0..h / cell {
        for cx in 0..w / cell {
            let mut sum = 0.0;
            for y in cy * cell..(cy + 1) * cell {
                for x in cx * cell..(cx + 1) * cell {
                    sum += light(samples[(y * w + x) * 3 + 1]);
                }
            }
            cells.push(sum / (cell * cell) as f64);
        }
    }
    let whole = cells.iter().sum::<f64>() / cells.len() as f64;
    let worst = (cells.iter())
        .map(|c| (c / whole - 1.0).abs())
        .fold(0.0, f64::max);
    (whole, worst)
}

/// The next part of `frames` that is lit, its green a tenth of full scale or more, and whose
/// unevenness `fits`: those before it are of frames made before what changed reached the
/// live view. Its unevenness.
async fn until_lit(frames: &mut Frames, what: &str, fits: impl Fn(f64) -> bool) -> f64 {
    let looking = async {
        loop {
            let frame = frames.next().await.unwrap().expect("the stream goes on");
            let (lit, uneven) = green(&frame);
            if lit >= 0.1 && fits(uneven) {
                return uneven;
            }
        }
    };
    wait::within(what, NET, looking).await.unwrap()
}

/// A run of the workflow `thing` on its own settings, once it has ended: its job, or why it
/// was refused.
async fn run(thing: &Thing) -> tetera_client::Result<Value> {
    let running = thing.run::<Value>("run", json!({}));
    wait::within("a workflow's run", RUN_NET, running)
        .await
        .unwrap()
}

/// A run of the workflow `thing`, which succeeded: its job's result.
async fn ran(thing: &Thing) -> Value {
    let job = run(thing).await.unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    job["result"].clone()
}

/// Why a run of the workflow `thing` was refused.
async fn refused(thing: &Thing) -> String {
    run(thing).await.unwrap_err().to_string()
}

/// Switches `illumination`'s light on or off, at the level it has.
async fn switch(illumination: &Thing, on: bool) {
    let said: bool = (illumination.run("set_led", json!({"led_on": on})).await).unwrap();
    assert_eq!(said, on);
}

#[tokio::test(flavor = "multi_thread")]
async fn darks_run_with_the_light_off_a_flat_with_it_on_and_the_empty_view_is_even() {
    // P3.08's fixed pattern on, through the camera's settings, as P3.08's kit test turns its
    // conditions on; the vignetting is on, at the camera's own.
    let camera = json!({"version": 1, "values": {
        "fixed_offset_e": 3.0,
        "fixed_response": 0.01,
        "hot_fraction": 2e-4,
    }});
    let server = Server::builder()
        .named("calibrated")
        .simulated()
        .illumination("sim-light")
        .seed(move |root| {
            root.write(
                Path::new("settings").join("device.sim-camera.json"),
                camera.to_string(),
            )?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let illumination = client.thing("illumination").await.unwrap();
    let (dark, flat) = (
        client.thing("dark").await.unwrap(),
        client.thing("flat").await.unwrap(),
    );

    // The darks: refused in the light; with it off, the light measured by two exposures,
    // and taken. A flat, the other way about.
    let said = refused(&dark).await;
    assert!(
        said.contains("the light's channel `transmitted` is on"),
        "{said}"
    );
    switch(&illumination, false).await;
    let said = refused(&flat).await;
    assert!(said.contains("the light is off"), "{said}");
    let darks = ran(&dark).await;
    let light = &darks["output"]["light"];
    assert_eq!(light["exposures_ms"].as_array().map(Vec::len), Some(2));
    assert!(light["lit"].as_f64().unwrap() < 0.01, "{darks}");

    // The flat, on an empty slide in the light.
    switch(&illumination, true).await;
    let simulation = client.thing("simulation").await.unwrap();
    simulation
        .run::<Value>("remove_sample", json!({}))
        .await
        .unwrap();
    let taken = ran(&flat).await;
    // It set an exposure of its own, towards its level, and the set has no dark at it: it
    // waits for one, as Checkpoint C's wizard takes the darks after the flat.
    let output = &taken["output"];
    assert_eq!(output["applies"], false, "{taken}");
    let exposure = &output["report"]["exposure_ms"];
    let summary = taken["summary"].as_str().unwrap();
    assert!(summary.contains("run `dark`"), "{summary}");
    // Until then, the live view of the empty slide is uneven: its dark is taken away, but
    // not the vignetting. On the main stream, as P3.06's own test of the live view looks.
    let preview = client.thing("preview").await.unwrap();
    let mut frames = settled_on(&preview, "mjpeg_stream").await;
    let before = until_lit(&mut frames, "a lit frame", |_| true).await;
    assert!(before > 0.05, "{before}");
    drop(frames);

    // The darks again, the flat's exposure among them, and the flat applies.
    switch(&illumination, false).await;
    let darks = ran(&dark).await;
    let output = &darks["output"];
    assert_eq!(output["flat_applies"], true, "{darks}");
    let exposures: Vec<&Value> = (output["darks"].as_array().unwrap().iter())
        .map(|d| &d["exposure_ms"])
        .collect();
    assert!(exposures.contains(&exposure), "{darks}");

    // In the light, the live view of the empty slide is even, as P3.06's Done-when asks.
    switch(&illumination, true).await;
    let mut frames = settled_on(&preview, "mjpeg_stream").await;
    let after = until_lit(&mut frames, "a lit frame even to 2 %", |u| u < 0.02).await;
    println!("the live view's unevenness: {before:.4} before the flat applies, {after:.4} after");
}
