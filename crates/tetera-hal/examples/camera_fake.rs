//! The fake camera driven through the `Camera` trait: its capabilities and features, a
//! snap, a stream with frames dropped on purpose, a software trigger, an automatic exposure
//! run once, a disconnection, and the events all of it gave.
//!
//! Run it with `cargo run -p tetera-hal --example camera_fake`; `-- --smoke` streams for a
//! quarter of the time.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Frame, Result, SystemClock};
use tetera_hal::camera::{Auto, Camera, CameraConfig, Trigger, describe};
use tetera_hal::contract::WAIT;
use tetera_hal::contract::camera::channel_sink;
use tetera_hal::fake::camera::{CameraFault, FakeCamera};

fn main() -> Result<()> {
    let smoke = std::env::args().any(|a| a == "--smoke");
    let seconds = if smoke { 0.25 } else { 1.0 };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = FakeCamera::new(clock.clone(), 30.0);
    let events = camera.subscribe();
    let cancel = Cancel::new();

    let caps = camera.capabilities();
    println!("{}, serial {:?}", caps.model, caps.serial);
    for mode in &caps.modes {
        let formats: Vec<String> = (mode.formats.iter())
            .map(|f| {
                let ms = f.exposure_ms.span;
                let (format, fps) = (describe(f.format), f.max_fps);
                format!(
                    "{format} up to {fps} fps, exposed {} to {} ms",
                    ms.min, ms.max
                )
            })
            .collect();
        println!(
            "  mode {}: {}, {} × {}, {:?}: {}",
            mode.id,
            mode.name,
            mode.width,
            mode.height,
            mode.field,
            formats.join("; ")
        );
    }
    let gain = caps.gain.map(|g| g.span);
    println!(
        "  gain {:?}, binned {:?} by {:?}, triggers {:?}, stamped by the {:?}",
        gain, caps.binnings, caps.binning_modes, caps.triggers, caps.stamps
    );
    println!("Its features:");
    for feature in camera.features() {
        println!(
            "  {} = {}: {}",
            feature.name,
            camera.feature(&feature.name)?,
            feature.schema()
        );
    }

    let config = CameraConfig {
        exposure: Duration::from_micros(20_004),
        gain: Some(2.04),
        ..camera.config()
    };
    camera.configure(&config)?;
    println!(
        "\nConfigured, rounded to the steps: {}",
        serde_json::to_string(&camera.config()).expect("JSON")
    );
    let bad = CameraConfig {
        mode: 7,
        gain: Some(99.0),
        ..config.clone()
    };
    println!("Refused: {}", camera.configure(&bad).unwrap_err());
    let frame = camera.snap(WAIT, &cancel)?;
    let (layout, meta) = (frame.layout(), frame.meta());
    println!(
        "Snapped frame {}: {} × {} {}, {} bytes, exposed {:?}",
        meta.seq,
        layout.width,
        layout.height,
        describe(layout.format),
        frame.data().len(),
        meta.exposure
    );

    let count = Arc::new(AtomicU64::new(0));
    let last = Arc::new(AtomicU64::new(0));
    let (n, l) = (count.clone(), last.clone());
    let start = clock.now();
    camera.start(Arc::new(move |f: Frame| {
        n.fetch_add(1, Ordering::Relaxed);
        l.store(f.meta().seq, Ordering::Relaxed);
    }))?;
    let half = Duration::from_secs_f64(seconds / 2.0);
    let _ = clock.wait_for(half, &cancel);
    camera.inject(CameraFault::DropFrames(2));
    camera.configure(&CameraConfig {
        exposure: Duration::from_millis(5),
        ..camera.config()
    })?;
    let _ = clock.wait_for(half, &cancel);
    camera.stop()?;
    let elapsed = clock.now().saturating_since(start).as_secs_f64();
    let got = count.load(Ordering::Relaxed);
    println!(
        "Streamed {got} frames in {elapsed:.2} s, {:.1} fps, the last numbered {}; 2 dropped \
         on purpose, the exposure changed live",
        got as f64 / elapsed,
        last.load(Ordering::Relaxed)
    );

    camera.configure(&CameraConfig {
        trigger: Trigger::Software,
        ..config.clone()
    })?;
    let (sink, frames) = channel_sink();
    camera.start(sink)?;
    for _ in 0..3 {
        camera.trigger()?;
    }
    let triggered = (0..3)
        .filter_map(|_| frames.recv_timeout(WAIT).ok())
        .count();
    camera.stop()?;
    println!("Triggered 3 times: {triggered} frames");

    camera.configure(&CameraConfig {
        exposure_auto: Auto::Once,
        trigger: Trigger::FreeRun,
        ..config
    })?;
    camera.start(Arc::new(drop::<Frame>))?;
    let settled = camera.wait(WAIT, &cancel)?;
    camera.stop()?;
    println!(
        "The exposure, run once, settled on {:?}, and is {:?} again",
        settled.exposure, settled.exposure_auto
    );

    camera.inject(CameraFault::Disconnect);
    println!(
        "Disconnected: a snap fails with \"{}\"",
        camera.snap(WAIT, &cancel).unwrap_err()
    );
    camera.inject(CameraFault::Reconnect);

    println!("\nIts events:");
    for event in events.try_iter() {
        println!("  {}", serde_json::to_string(&event).expect("JSON"));
    }
    if smoke {
        assert_eq!(triggered, 3, "a frame for each trigger");
        assert!(got > 0, "frames while streaming");
        println!("\nsmoke: ok");
    }
    Ok(())
}
