//! Measures a real Allied Vision camera through the core, as P0.14 asked (P2.26): each
//! format's frame rate, free-running at its least exposure, and at the default
//! configuration; the intervals between frames, and the frames lost; how a frame's arrival
//! jitters about its `exposure_start`, which the core maps from the camera's own ticks, and
//! how the two clocks drift; and, on a software trigger, how long after the trigger a frame
//! comes, and where the core places its `exposure_start`.
//!
//! ```text
//! cargo run --release -p tetera-vimba --example measure -- DEV_1AB22C00CBC8 [seconds]
//! ```
//!
//! Built for release, as the server ships: in a dev build `tetera-genicam` isn't optimised,
//! and its unpacking of a full frame in a packed format holds VmbC's thread long enough
//! to lose most of the camera's frames.
//!
//! It opens the camera named, by Vimba X's ID or its serial number, through the transport
//! layers `VmbC.xml` names, runs each stream for `seconds` (15 unless given), and prints a
//! markdown table of each. It writes only the working settings the core drives, and loads
//! the camera's default user set as it ends, leaving the camera as it powers up. Run it on
//! a quiet machine: what else runs shows in the intervals.

use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;
use tetera_core::{Clock, Frame, MonoTime, SystemClock};
use tetera_genicam::{FeatureValue, GenicamCamera, GenicamSdk, Lost};
use tetera_hal::{Camera, CameraConfig, Trigger};
use tetera_vimba::{Vimba, VimbaX};

/// A frame as it came: its number, when it came, and when the core says its exposure began.
#[derive(Debug, Clone, Copy)]
struct Came {
    seq: u64,
    arrival: MonoTime,
    start: MonoTime,
    lost: u64,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let id = args.next().expect("the camera's ID or serial number");
    let seconds: u64 = args
        .next()
        .map_or(15, |s| s.parse().expect("whole seconds"));
    let session = VimbaX::load()
        .expect("Vimba X")
        .start(None)
        .expect("it starts");
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = GenicamCamera::open(sdk.clone(), Some(&id), clock.clone()).expect("it opens");
    let caps = camera.capabilities();
    let base = caps.default_config();
    println!("# {} {:?}\n", caps.model, caps.serial);
    println!(
        "| Stream | Frames | Rate (fps) | Most (fps) | Interval median (ms) | p99 (ms) | Most \
         (ms) | Lost | Arrival less start (ms) | Jitter σ (µs) | Jitter p99 (µs) | Jitter most \
         (µs) | Drift (ppm) |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut runs: Vec<(String, CameraConfig, f64)> = Vec::new();
    for f in &caps.modes[0].formats {
        let least = Duration::from_secs_f64(f.exposure_ms.span.min / 1e3);
        let config = caps.rounded(&CameraConfig {
            format: f.format,
            exposure: least,
            ..base.clone()
        });
        runs.push((
            format!("{:?} at its least exposure", f.format),
            config,
            f.max_fps,
        ));
    }
    let first = caps.modes[0].formats[0].max_fps;
    runs.push(("the default configuration".into(), base.clone(), first));
    for (name, config, most) in &runs {
        let came = free_run(&camera, config, Duration::from_secs(seconds), &clock);
        println!("{}", row(name, &came, *most));
    }
    triggered(&camera, &base, &clock);
    camera.configure(&base).expect("the default configuration");
    drop(camera);
    let info = (sdk.cameras().expect("the cameras").into_iter())
        .find(|c| c.id == id || c.serial == id)
        .expect("the camera, listed again");
    let dev = (sdk.open(&info, Lost::new(|_| {}))).expect("it opens again");
    let default = FeatureValue::Enumeration("Default".into());
    (dev.set("UserSetSelector", &default)).expect("the default set chosen");
    dev.execute("UserSetLoad").expect("the default set loads");
}

/// Free-running at `config` for `run`: each frame as it came, by `clock`, the core's, on
/// which it gives `exposure_start`: a [`SystemClock`]'s time starts as it is made.
fn free_run(
    camera: &GenicamCamera,
    config: &CameraConfig,
    run: Duration,
    clock: &Arc<dyn Clock>,
) -> Vec<Came> {
    camera.configure(config).expect("configured");
    let (send, frames) = channel();
    let stamp = Arc::clone(clock);
    let sink = move |frame: Frame| {
        let arrival = stamp.now();
        let meta = frame.meta();
        let _ = send.send(Came {
            seq: meta.seq,
            arrival,
            start: meta.exposure_start.mono,
            lost: meta.dropped_before,
        });
    };
    camera.start(Arc::new(sink)).expect("it streams");
    let first = frames
        .recv_timeout(Duration::from_secs(30))
        .expect("a frame");
    let until = first.arrival.saturating_add(run);
    let mut came = vec![first];
    while came.last().expect("a frame").arrival < until {
        came.push(
            frames
                .recv_timeout(Duration::from_secs(30))
                .expect("a frame"),
        );
    }
    camera.stop().expect("it stops");
    came
}

/// A table's row for the frames `came`, of a stream whose fastest is `most` frames a second.
fn row(name: &str, came: &[Came], most: f64) -> String {
    let n = came.len();
    let span = ns(came[n - 1].arrival) - ns(came[0].arrival);
    let rate = (n - 1) as f64 / (span / 1e9);
    let mut gaps: Vec<f64> = (came.windows(2))
        .map(|w| (ns(w[1].arrival) - ns(w[0].arrival)) / 1e6)
        .collect();
    gaps.sort_by(f64::total_cmp);
    // The core numbers a frame it missed as it would have come, and says the frames lost
    // before each it delivers.
    let lost: u64 = came.iter().map(|c| c.lost).sum();
    let numbered = came[n - 1].seq - came[0].seq + 1;
    assert_eq!(
        numbered,
        n as u64 + lost - came[0].lost,
        "the core's numbers"
    );
    // Arrival less exposure_start, fitted to a line through time: its slope is the clocks'
    // drift, what is left about it the jitter.
    let t: Vec<f64> = came
        .iter()
        .map(|c| (ns(c.arrival) - ns(came[0].arrival)) / 1e9)
        .collect();
    let d: Vec<f64> = came
        .iter()
        .map(|c| (ns(c.arrival) - ns(c.start)) / 1e6)
        .collect();
    let (slope, offset) = fit(&t, &d);
    let mut left: Vec<f64> = (t.iter().zip(&d))
        .map(|(t, d)| (d - (offset + slope * t)) * 1e3)
        .collect();
    let sigma = (left.iter().map(|r| r * r).sum::<f64>() / n as f64).sqrt();
    left.iter_mut().for_each(|r| *r = r.abs());
    left.sort_by(f64::total_cmp);
    let mean_d = d.iter().sum::<f64>() / n as f64;
    format!(
        "| {name} | {n} | {rate:.3} | {most:.3} | {:.3} | {:.3} | {:.3} | {lost} | {mean_d:.3} | \
         {sigma:.1} | {:.1} | {:.1} | {:.2} |",
        gaps[gaps.len() / 2],
        gaps[(gaps.len() * 99 / 100).min(gaps.len() - 1)],
        gaps[gaps.len() - 1],
        left[(left.len() * 99 / 100).min(left.len() - 1)],
        left[left.len() - 1],
        slope * 1e3,
    )
}

/// On a software trigger, at `base`: how long after each trigger its frame comes, and where
/// the core places its exposure's start, from the trigger.
fn triggered(camera: &GenicamCamera, base: &CameraConfig, clock: &Arc<dyn Clock>) {
    let config = CameraConfig {
        trigger: Trigger::Software,
        ..base.clone()
    };
    camera.configure(&config).expect("on a software trigger");
    let (send, frames) = channel();
    let stamp = Arc::clone(clock);
    let sink = move |frame: Frame| {
        let _ = send.send((stamp.now(), frame.meta().exposure_start.mono));
    };
    camera.start(Arc::new(sink)).expect("it streams");
    let (mut comes, mut starts) = (Vec::new(), Vec::new());
    for _ in 0..100 {
        let at = clock.now();
        camera.trigger().expect("triggered");
        let (arrival, start) = frames
            .recv_timeout(Duration::from_secs(30))
            .expect("its frame");
        comes.push((ns(arrival) - ns(at)) / 1e6);
        starts.push((ns(start) - ns(at)) / 1e6);
    }
    camera.stop().expect("it stops");
    let spread = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        format!(
            "least {:.3}, median {:.3}, most {:.3}",
            v[0],
            v[v.len() / 2],
            v[v.len() - 1]
        )
    };
    println!(
        "\nOn a software trigger at {:?}, 100 frames: each came {} ms after its trigger; the \
         core placed its exposure's start {} ms after it.",
        base.exposure,
        spread(&mut comes),
        spread(&mut starts)
    );
}

/// A time on the monotonic clock in nanoseconds, as a float.
fn ns(t: MonoTime) -> f64 {
    t.0 as f64
}

/// The least-squares line through `(x, y)`: its slope and its offset.
fn fit(x: &[f64], y: &[f64]) -> (f64, f64) {
    let n = x.len() as f64;
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let sxy: f64 = x.iter().zip(y).map(|(x, y)| (x - mx) * (y - my)).sum();
    let sxx: f64 = x.iter().map(|x| (x - mx) * (x - mx)).sum();
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (slope, my - slope * mx)
}
