//! What P0.14 left for a real camera, on an Allied Vision one (P2.26): whether it takes a
//! new exposure or gain while it streams, and how its automatic exposure settles, run once
//! and continuously. With `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, as `camera.rs`
//! is.
//!
//! The camera sees whatever is before it, so nothing is assumed of the scene but that it is
//! lit and still: the camera's own automatic exposure finds an exposure for it first, and
//! frames are compared with frames.

mod common;

use serde_json::Value;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tetera_core::{Cancel, Clock, Frame, SystemClock};
use tetera_genicam::{GenicamCamera, GenicamSdk};
use tetera_hal::{Auto, Camera, CameraCapabilities, CameraConfig, CameraEvent};
use tetera_vimba::Vimba;

/// A frame, as the checks need it: its place, what it says it was taken at, and how bright
/// it is, in 8-bit levels.
#[derive(Debug, Clone, Copy)]
struct Seen {
    seq: u64,
    exposure: Duration,
    gain: f64,
    mean: f64,
}

impl Seen {
    fn of(frame: &Frame) -> Seen {
        let bits = frame.layout().format.significant_bits().unwrap_or(8);
        let scale = f64::from(1u32 << (bits - 8));
        Seen {
            seq: frame.meta().seq,
            exposure: frame.meta().exposure,
            gain: frame.meta().gain,
            mean: common::mean(frame, 16) / scale,
        }
    }
}

/// A stream's frames, as they come: the sink keeps what the checks need of each, and lets
/// the frame go back to the pool at once.
struct Stream(Receiver<Seen>);

impl Stream {
    fn start(camera: &GenicamCamera) -> Stream {
        let (send, frames) = channel();
        let sink = move |frame: Frame| {
            let _ = send.send(Seen::of(&frame));
        };
        camera.start(Arc::new(sink)).expect("it streams");
        Stream(frames)
    }

    /// The next frame.
    fn next(&self) -> Seen {
        (self.0.recv_timeout(common::CAMERA_NET)).expect("a frame comes")
    }

    /// The next `n` frames.
    fn take(&self, n: usize) -> Vec<Seen> {
        (0..n).map(|_| self.next()).collect()
    }
}

/// How bright the camera's automatic exposure aims a frame, and how near it is content, in
/// 8-bit levels: its `IntensityControllerTarget` and `IntensityControllerTolerance`, in
/// percent of the whole scale.
struct Aim {
    target: f64,
    tolerance: f64,
}

#[test]
fn it_takes_new_settings_while_streaming_and_settles_by_itself() {
    let Some(id) = common::camera("a camera's live settings") else {
        return;
    };
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = GenicamCamera::open(sdk, Some(&info.id), clock.clone());
    let camera = camera.unwrap_or_else(|e| panic!("{id} opens: {e}"));
    let caps = camera.capabilities();
    let base = caps.default_config();
    let events = camera.subscribe();
    let percent = |name: &str| match camera.feature(name) {
        Ok(Value::Number(n)) => n.as_f64().expect("a number") * 255.0 / 100.0,
        other => panic!("{name}: {other:?}"),
    };
    let aim = Aim {
        target: percent("IntensityControllerTarget"),
        tolerance: percent("IntensityControllerTolerance"),
    };

    let settled = once(&camera, &base, &aim, &*clock);
    let long = caps.rounded(&CameraConfig {
        exposure: settled.exposure.min(Duration::from_millis(200)),
        ..settled.clone()
    });
    let short = caps.rounded(&CameraConfig {
        exposure: long.exposure / 4,
        ..long.clone()
    });
    let exposed = live(&camera, &short, &long, 4.0, |s| s.exposure == long.exposure);
    let brighter = caps.rounded(&CameraConfig {
        gain: Some(4.0),
        ..short.clone()
    });
    let gained = live(&camera, &short, &brighter, 4.0, |s| s.gain == 4.0);
    continuous(&camera, &caps, &settled, &aim);
    camera.configure(&base).expect("the default configuration");
    eprintln!(
        "frames labelled with a change before they showed it: {exposed} for the exposure, \
         {gained} for the gain"
    );

    // Each check started its stream once, and stopped it once: a change while streaming
    // never restarted it.
    let events: Vec<CameraEvent> = events.try_iter().collect();
    let started = (events.iter()).filter(|e| matches!(e, CameraEvent::Started));
    let stopped = (events.iter()).filter(|e| matches!(e, CameraEvent::Stopped));
    assert_eq!((started.count(), stopped.count()), (4, 4), "{events:#?}");
}

/// A run `Once`, from the default exposure: it settles, `wait` says what it chose, and the
/// frames that follow, labelled with it, are as bright as the camera aims.
fn once(camera: &GenicamCamera, base: &CameraConfig, aim: &Aim, clock: &dyn Clock) -> CameraConfig {
    let once = CameraConfig {
        exposure_auto: Auto::Once,
        ..base.clone()
    };
    camera.configure(&once).expect("a run Once");
    let began = clock.now();
    let stream = Stream::start(camera);
    let settled = camera.wait(common::CAMERA_NET, &Cancel::new());
    let settled = settled.unwrap_or_else(|e| panic!("it settles: {e}"));
    let took = clock.now().saturating_since(began);
    assert_eq!(settled.exposure_auto, Auto::Off, "{settled:?}");
    assert_eq!(camera.config(), settled);
    let mut came = stream.0.try_iter().count();
    let mut seen = stream.next();
    while seen.exposure != settled.exposure {
        came += 1;
        seen = stream.next();
    }
    let after = stream.take(4);
    camera.stop().expect("it stops");
    let mean = median(after.iter().map(|s| s.mean));
    eprintln!(
        "Once from {:?} settled at {:?} after {took:?} and {came} frames: mean {mean:.1}, \
         the camera aiming at {:.1} ± {:.1}",
        base.exposure, settled.exposure, aim.target, aim.tolerance
    );
    assert!(
        (mean - aim.target).abs() <= aim.tolerance + 255.0 * 0.05,
        "settled, the frames' mean is {mean:.1}, where the camera aims at {:.1} ± {:.1}",
        aim.target,
        aim.tolerance
    );
    settled
}

/// `from`, then `to` while streaming, a change of `factor` in the light a frame takes: the
/// stream goes on, frame after frame, and the change reaches the frames within a few. Says
/// how many came labelled with the change, as `labelled` reads it, before they showed it.
fn live(
    camera: &GenicamCamera,
    from: &CameraConfig,
    to: &CameraConfig,
    factor: f64,
    labelled: impl Fn(&Seen) -> bool,
) -> usize {
    camera.configure(from).expect("the first setting");
    let stream = Stream::start(camera);
    let before = stream.take(6);
    camera.configure(to).expect("a live change");
    let after = stream.take(12);
    camera.stop().expect("it stops");
    let what = format!(
        "from {:?} at gain {:?} to {:?} at gain {:?}",
        from.exposure, from.gain, to.exposure, to.gain
    );
    let all: Vec<&Seen> = before.iter().chain(&after).collect();
    for pair in all.windows(2) {
        assert_eq!(pair[1].seq, pair[0].seq + 1, "{what}: frame after frame");
    }
    assert!(!before.iter().any(&labelled), "{what}: {before:#?}");
    let old = median(before[2..].iter().map(|s| s.mean));
    let new = median(after[after.len() - 6..].iter().map(|s| s.mean));
    assert!(
        old >= 4.0,
        "{what}: the scene is too dark to see a change by, its mean {old:.1}: light it"
    );
    let ratio = new / old;
    assert!(
        ratio > factor * 0.6 && ratio < factor * 1.4,
        "{what}: the frames are {ratio:.2} times as bright, not about {factor}: {all:#?}"
    );
    let middle = (old + new) / 2.0;
    let labelled_from = after.iter().position(&labelled).expect("labelled");
    let shown_from = (after.iter()).position(|s| s.mean > middle).expect("shown");
    assert!(
        after[labelled_from..].iter().all(&labelled),
        "{what}: once labelled, every frame is: {after:#?}"
    );
    assert!(
        after[shown_from..].iter().all(|s| s.mean > middle),
        "{what}: once shown, the change stays: {after:#?}"
    );
    assert!(
        labelled_from <= shown_from,
        "{what}: a frame showed the change before it was labelled with it: {after:#?}"
    );
    let early = shown_from - labelled_from;
    assert!(
        early <= 3,
        "{what}: {early} frames came labelled with the change before they showed it: \
         {after:#?}"
    );
    early
}

/// Continuously, from an eighth of what `Once` chose: the frames come as bright as the
/// camera aims, the configuration follows the camera's exposure, and so do the frames'
/// labels; turned off, the exposure stays where it was.
fn continuous(
    camera: &GenicamCamera,
    caps: &CameraCapabilities,
    settled: &CameraConfig,
    aim: &Aim,
) {
    let from = caps.rounded(&CameraConfig {
        exposure: settled.exposure / 8,
        exposure_auto: Auto::Continuous,
        ..settled.clone()
    });
    camera.configure(&from).expect("continuously");
    let stream = Stream::start(camera);
    let near = |s: &Seen| (s.mean - aim.target).abs() <= aim.tolerance + 255.0 * 0.05;
    let mut run = 0;
    let mut frames = 0;
    while run < 4 {
        let seen = stream.next();
        frames += 1;
        run = if near(&seen) && seen.exposure != from.exposure {
            run + 1
        } else {
            0
        };
        assert!(
            frames < 600,
            "continuously, the frames never came as bright as aimed"
        );
    }
    let now = camera.config();
    assert_eq!(now.exposure_auto, Auto::Continuous);
    let ratio = now.exposure.as_secs_f64() / settled.exposure.as_secs_f64();
    assert!(
        (0.5..2.0).contains(&ratio),
        "continuously at {:?}, where Once settled at {:?}",
        now.exposure,
        settled.exposure
    );
    let last = stream.take(4);
    let labels: Vec<Duration> = last.iter().map(|s| s.exposure).collect();
    let label = labels[3].as_secs_f64() / camera.config().exposure.as_secs_f64();
    assert!(
        (0.9..1.1).contains(&label),
        "the frames' labels, {labels:?}, follow the camera, {:?}",
        camera.config().exposure
    );
    eprintln!(
        "Continuously from {:?}: as bright as aimed after {frames} frames, at {:?}",
        from.exposure, now.exposure
    );
    let held = CameraConfig {
        exposure_auto: Auto::Off,
        ..camera.config()
    };
    camera.configure(&held).expect("turned off");
    let held = camera.config();
    let after = stream.take(6);
    camera.stop().expect("it stops");
    assert!(
        after[2..]
            .iter()
            .all(|s| s.exposure == held.exposure && near(s)),
        "turned off, the exposure stays at {:?}: {after:#?}",
        held.exposure
    );
}

/// The middle of `values`.
fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}
