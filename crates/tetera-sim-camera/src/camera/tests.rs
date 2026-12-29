//! The camera's own tests: the HAL's contract, its capabilities and timing, its pacing on the
//! clock, the frames it loses and says so, its faults, what it draws through the instrument's
//! devices, its focus, and its truth.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use tetera_core::{ErrorKind, ManualClock, SystemClock, Um};
use tetera_hal::contract;
use tetera_hal::contract::camera::channel_sink;
use tetera_hal::fake::illumination::FakeIllumination;
use tetera_hal::fake::objective::{FakeTurret, TURN};
use tetera_hal::fake::stage::{FakeStage, Pace};
use tetera_hal::stage::{Backlash, StageCapabilities, StageEvent, StageReading, Velocity};
use tetera_sim_sample::{BlobConfig, GlassConfig, SpecimenConfig, Surface, TissueConfig};
use tetera_sim_stage::VirtualStageConfig;

/// The safety net: past it a test fails rather than hangs. Never a measure: frames are drawn
/// on rayon's pool, which the crate's tests share, so a small one may wait behind another
/// test's large one.
const NET: Duration = Duration::from_secs(60);

/// The black level, in counts of 12 bits.
const BLACK: f64 = 100.0;

/// A small sensor, quick to draw, at 100 full frames a second.
fn small() -> SimCameraSettings {
    SimCameraSettings {
        width: 96,
        height: 64,
        max_fps: 100.0,
        ..SimCameraSettings::default()
    }
}

/// The same, on a section of tissue, 4 µm thick: something in every frame.
fn tissue() -> SimCameraSettings {
    SimCameraSettings {
        specimen: SpecimenConfig::Tissue(TissueConfig::default()),
        ..small()
    }
}

/// The same, on clear glass.
fn glass() -> SimCameraSettings {
    SimCameraSettings {
        specimen: SpecimenConfig::Glass(GlassConfig::default()),
        ..small()
    }
}

/// A camera on a clock the test moves, imaging a fake stage's slide.
struct Bench {
    clock: ManualClock,
    stage: Arc<FakeStage>,
    camera: VirtualCamera,
}

impl Bench {
    fn new(settings: &SimCameraSettings) -> Self {
        Self::on(ManualClock::default(), settings, None, None)
    }

    /// On `clock`, through `turret` and in `light` if given.
    fn on(
        clock: ManualClock,
        settings: &SimCameraSettings,
        turret: Option<Arc<dyn ObjectiveTurret>>,
        light: Option<(Arc<dyn Illumination>, String)>,
    ) -> Self {
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(FakeStage::new(shared.clone(), Pace::Instant));
        let rig = Rig {
            stage: stage.clone(),
            turret,
            light,
        };
        let camera = VirtualCamera::new(shared, rig, settings).expect("a camera");
        Self {
            clock,
            stage,
            camera,
        }
    }

    /// Moves the stage to (`x`, `y`, `z`) µm, at once.
    fn to(&self, x: f64, y: f64, z: f64) {
        (self.stage)
            .move_to(StagePos::new(Um(x), Um(y), Um(z)), None)
            .expect("a move");
    }

    /// A snap, the clock stepped through its exposure and read-out.
    fn snap(&self) -> Frame {
        self.snap_among(0)
    }

    /// A snap, `others` waiting on the clock beside it.
    fn snap_among(&self, others: usize) -> Frame {
        let span = self.camera.timing().expect("its timing").span();
        std::thread::scope(|s| {
            let shot = s.spawn(|| self.camera.snap(NET, &Cancel::new()));
            assert!(
                self.clock.wait_for_waiters(others + 1, NET),
                "a snap waits on its clock"
            );
            self.clock.advance(span);
            shot.join().expect("the snap").expect("a frame")
        })
    }

    /// Steps the clock to `t`, once the stream waits on it.
    fn step_to(&self, t: MonoTime) {
        assert!(
            self.clock.wait_for_waiters(1, NET),
            "the stream waits on its clock"
        );
        self.clock.advance_to(t);
    }
}

/// `n` times `d` from the clock's start.
fn after(d: Duration, n: u32) -> MonoTime {
    MonoTime::ZERO.saturating_add(d * n)
}

/// Runs `test` on a thread of its own, failing past `net`: a camera that won't stop, or
/// won't let a stream go, fails the test rather than hangs it. Its own failure is its own.
fn within(net: Duration, test: impl FnOnce() + Send + 'static) {
    let (done, finished) = channel();
    let running = std::thread::spawn(move || {
        test();
        let _ = done.send(());
    });
    if finished.recv_timeout(net) == Err(RecvTimeoutError::Timeout) {
        panic!("it hung past {net:?}");
    }
    if let Err(panic) = running.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Waits until `what` holds, failing past the net.
fn until(what: impl Fn() -> bool) {
    let clock = SystemClock::new();
    let give_up = clock.now().saturating_add(NET);
    while !what() {
        assert!(clock.now() < give_up, "what was awaited never came");
        std::thread::yield_now();
    }
}

/// The kind of the error `result` is.
fn kind<T: std::fmt::Debug>(result: Result<T>) -> ErrorKind {
    match result {
        Ok(v) => panic!("an error was due, not {v:?}"),
        Err(e) => e.kind(),
    }
}

/// A frame's counts, row by row.
fn counts(frame: &Frame) -> Vec<f64> {
    let l = frame.layout();
    let wide = l.format.bytes_per_sample() == 2;
    (frame.data().chunks(l.stride).take(l.height as usize))
        .flat_map(|row| {
            (0..l.width as usize).map(move |c| {
                if wide {
                    f64::from(u16::from_le_bytes([row[2 * c], row[2 * c + 1]]))
                } else {
                    f64::from(row[c])
                }
            })
        })
        .collect()
}

/// An image: its values row by row, its width and its height.
type Image = (Vec<f64>, usize, usize);

/// Each whole 2 × 2 tile of a frame's mosaic, its sites summed: its light in an image half the
/// size, whose pixels are all alike.
fn tiles(frame: &Frame) -> Image {
    let l = frame.layout();
    let (w, h) = (l.width as usize, l.height as usize);
    let c = counts(frame);
    let (tw, th) = (w / 2, h / 2);
    let mut out = vec![0.0; tw * th];
    for j in 0..th {
        for i in 0..tw {
            let at = |dx: usize, dy: usize| c[(2 * j + dy) * w + 2 * i + dx];
            out[j * tw + i] = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
        }
    }
    (out, tw, th)
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

fn deviation(v: &[f64]) -> f64 {
    let m = mean(v);
    (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

/// How sharp an image is: its normalised variance, its variance over its mean's square,
/// which the noise adds to alike at every focus.
fn sharpness((v, _, _): &Image) -> f64 {
    (deviation(v) / mean(v)).powi(2)
}

/// The shift, up to `most` pixels each way, that best lays `b` on `a`: `b` at (x, y) is `a`
/// at (x + dx, y + dy).
fn shift((a, w, h): &Image, (b, _, _): &Image, most: i64) -> (i64, i64) {
    let (w, h) = (*w as i64, *h as i64);
    let mut best = (f64::INFINITY, (0, 0));
    for dy in -most..=most {
        for dx in -most..=most {
            let (mut sum, mut n) = (0.0, 0.0);
            for y in 0.max(-dy)..h.min(h - dy) {
                for x in 0.max(-dx)..w.min(w - dx) {
                    let d = a[((y + dy) * w + x + dx) as usize] - b[(y * w + x) as usize];
                    sum += d * d;
                    n += 1.0;
                }
            }
            if sum / n < best.0 {
                best = (sum / n, (dx, dy));
            }
        }
    }
    best.1
}

/// The events said, of the kinds `keep` keeps.
fn said(events: &Receiver<CameraEvent>, keep: fn(&CameraEvent) -> bool) -> Vec<CameraEvent> {
    events.try_iter().filter(keep).collect()
}

fn dropped(e: &CameraEvent) -> bool {
    matches!(e, CameraEvent::Dropped { .. })
}

// The HAL's contract, its capabilities and its timing.

#[test]
fn the_camera_keeps_the_hals_camera_contract() {
    // The contract waits on its frames past `NET` at most, but a camera that won't let a
    // stream go hangs it: the watch is the test's.
    within(NET * 5, || {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let make = || -> Box<dyn Camera> {
            let stage = Arc::new(FakeStage::new(clock.clone(), Pace::Instant));
            let camera = VirtualCamera::new(clock.clone(), Rig::stage(stage), &small());
            Box::new(camera.expect("a camera"))
        };
        contract::camera::all(&make, NET);
    });
}

#[test]
fn its_modes_are_its_sensor_whole_and_binned_on_the_chip_at_their_rates() {
    let caps = capabilities(&SimCameraSettings::default());
    let modes: Vec<_> = (caps.modes.iter())
        .map(|m| (m.id, m.width, m.height, m.pixel_um, m.formats[0].max_fps))
        .collect();
    assert_eq!(
        modes,
        [
            (0, 1_600, 1_200, Some(2.4), 15.0),
            (1, 800, 600, Some(4.8), 30.0),
            (2, 400, 300, Some(9.6), 60.0)
        ]
    );
    for mode in &caps.modes {
        let formats: Vec<_> = mode.formats.iter().map(|f| f.format).collect();
        let rggb = BayerPattern::Rggb;
        assert_eq!(
            formats,
            [
                PixelFormat::Bayer16 {
                    pattern: rggb,
                    significant_bits: 12
                },
                PixelFormat::Bayer16 {
                    pattern: rggb,
                    significant_bits: 16
                },
                PixelFormat::Bayer8 { pattern: rggb }
            ]
        );
    }
    let config = caps.default_config();
    assert_eq!(
        (config.mode, config.exposure, config.gain),
        (0, Duration::from_millis(10), Some(1.0))
    );
    assert_eq!(caps.triggers, [Trigger::FreeRun, Trigger::Software]);
}

#[test]
fn a_frames_rows_read_out_in_its_modes_fastest_frame_and_it_comes_each_frame_time() {
    let b = Bench::new(&SimCameraSettings::default());
    let t = b.camera.timing().unwrap();
    // 15 full frames a second over 1,200 rows; a row exposes for 10 ms.
    assert_eq!(t.line_time, Duration::from_secs_f64(1.0 / 15.0) / 1_200);
    assert_eq!(t.span(), t.line_time * 1_199 + Duration::from_millis(10));
    assert_eq!(t.interval, Duration::from_secs_f64(1.0 / 15.0));
    // A longer exposure than the read-out paces the frames by itself; a rate held lower, by
    // the rate.
    let caps = b.camera.capabilities();
    let long = CameraConfig {
        exposure: Duration::from_millis(200),
        ..caps.default_config()
    };
    b.camera.configure(&long).unwrap();
    assert_eq!(
        b.camera.timing().unwrap().interval,
        b.camera.config().exposure
    );
    let held = CameraConfig {
        frame_rate: Some(2.0),
        ..caps.default_config()
    };
    b.camera.configure(&held).unwrap();
    assert_eq!(
        b.camera.timing().unwrap().interval,
        Duration::from_millis(500)
    );
    // The binned modes read out in half and a quarter of the time, over half and a quarter
    // of the rows.
    let binned = CameraConfig {
        mode: 2,
        ..caps.default_config()
    };
    b.camera.configure(&binned).unwrap();
    let t = b.camera.timing().unwrap();
    assert_eq!(t.line_time, Duration::from_secs_f64(1.0 / 60.0) / 300);
    // A region reads out only its own rows, each as fast as the mode's; a binning on top
    // takes two of the mode's rows for each of its own.
    let per_row = Duration::from_secs_f64(1.0 / 15.0) / 1_200;
    let region = CameraConfig {
        roi: Some(Rect::new(0, 400, 1_600, 200)),
        ..caps.default_config()
    };
    b.camera.configure(&region).unwrap();
    let t = b.camera.timing().unwrap();
    assert_eq!((t.line_time, t.rows), (per_row, 200));
    assert_eq!(t.interval, Duration::from_secs_f64(1.0 / 15.0));
    let on_top = CameraConfig {
        binning: Binning { x: 2, y: 2 },
        ..caps.default_config()
    };
    b.camera.configure(&on_top).unwrap();
    let t = b.camera.timing().unwrap();
    assert_eq!((t.line_time, t.rows), (per_row * 2, 600));
}

// Its frames, paced on the clock.

#[test]
fn a_free_running_stream_gives_a_frame_each_frame_time_on_its_clock() {
    let b = Bench::new(&small());
    let t = b.camera.timing().unwrap();
    let (sink, frames) = channel_sink();
    b.camera.start(sink).unwrap();
    for k in 0..4 {
        let start = after(t.interval, k);
        b.step_to(start.saturating_add(t.span()));
        let frame = frames.recv_timeout(NET).expect("a frame");
        let meta = frame.meta();
        assert_eq!(
            (meta.seq, meta.exposure_start.mono, meta.dropped_before),
            (u64::from(k), start, 0)
        );
        assert_eq!(meta.exposure_end, start.saturating_add(t.exposure));
        assert_eq!(meta.line_time, Some(t.line_time));
    }
    b.camera.stop().unwrap();
    assert_eq!(b.camera.lost(), 0);
}

#[test]
fn a_software_trigger_takes_a_frame_from_when_it_comes() {
    let b = Bench::new(&small());
    let triggered = CameraConfig {
        trigger: Trigger::Software,
        ..b.camera.config()
    };
    b.camera.configure(&triggered).unwrap();
    let span = b.camera.timing().unwrap().span();
    let (sink, frames) = channel_sink();
    b.camera.start(sink).unwrap();
    for k in 0..2 {
        b.clock.advance(Duration::from_millis(35));
        assert_eq!(frames.try_recv().unwrap_err(), TryRecvError::Empty);
        let at = b.clock.now();
        b.camera.trigger().unwrap();
        b.step_to(at.saturating_add(span));
        let frame = frames.recv_timeout(NET).expect("its frame");
        assert_eq!(
            (frame.meta().seq, frame.meta().exposure_start.mono),
            (k, at)
        );
    }
    b.camera.stop().unwrap();
}

// The frames it loses, counted and said.

#[test]
fn a_sink_slower_than_the_frames_loses_those_it_falls_behind_by_and_counts_them() {
    let b = Bench::new(&small());
    let t = b.camera.timing().unwrap();
    let events = b.camera.subscribe();
    let (entered, held) = channel::<()>();
    let (go, wait) = channel::<()>();
    let (out, frames) = channel::<Frame>();
    let (entered, wait, out) = (Mutex::new(entered), Mutex::new(wait), Mutex::new(out));
    let first = AtomicBool::new(true);
    let sink: Arc<dyn FrameSink> = Arc::new(move |frame: Frame| {
        // The first frame is held up until the test lets it go.
        if first.swap(false, Ordering::SeqCst) {
            let _ = lock(&entered).send(());
            let _ = lock(&wait).recv();
        }
        let _ = lock(&out).send(frame);
    });
    b.camera.start(sink).unwrap();
    b.step_to(after(t.interval, 0).saturating_add(t.span()));
    held.recv_timeout(NET)
        .expect("the sink holds up the first frame");
    // Three and a half frame times pass while it does: the next frame is two and a half late
    // as it is let go, so two are lost.
    b.clock.advance(t.interval * 3 + t.interval / 2);
    go.send(()).unwrap();
    assert_eq!(frames.recv_timeout(NET).expect("the first").meta().seq, 0);
    let next = frames.recv_timeout(NET).expect("the next");
    let meta = next.meta();
    assert_eq!(
        (meta.seq, meta.dropped_before, meta.exposure_start.mono),
        (3, 2, after(t.interval, 3))
    );
    b.camera.stop().unwrap();
    assert_eq!(b.camera.lost(), 2);
    assert_eq!(
        said(&events, dropped),
        [CameraEvent::Dropped {
            count: 2,
            reason: DropReason::Missed
        }]
    );
}

#[test]
fn a_sink_that_keeps_its_frames_runs_the_pool_dry_and_the_frame_without_a_buffer_is_lost() {
    let b = Bench::new(&small());
    let t = b.camera.timing().unwrap();
    let events = b.camera.subscribe();
    let (sink, frames) = channel_sink();
    b.camera.start(sink).unwrap();
    let end = |k: u32| after(t.interval, k).saturating_add(t.span());
    let kept: Vec<Frame> = (0..POOL as u32)
        .map(|k| {
            b.step_to(end(k));
            frames.recv_timeout(NET).expect("a frame")
        })
        .collect();
    b.step_to(end(POOL as u32));
    let lost = loop {
        match events.recv_timeout(NET).expect("an event") {
            e @ CameraEvent::Dropped { .. } => break e,
            _ => continue,
        }
    };
    assert_eq!(
        lost,
        CameraEvent::Dropped {
            count: 1,
            reason: DropReason::NoBuffer
        }
    );
    drop(kept);
    b.step_to(end(POOL as u32 + 1));
    let frame = frames
        .recv_timeout(NET)
        .expect("a frame once a buffer is back");
    assert_eq!(
        (frame.meta().seq, frame.meta().dropped_before),
        (POOL as u64 + 1, 1)
    );
    b.camera.stop().unwrap();
    assert_eq!(b.camera.lost(), 1);
}

#[test]
fn frames_dropped_on_demand_are_lost_as_missed_and_counted() {
    let b = Bench::new(&small());
    let t = b.camera.timing().unwrap();
    let events = b.camera.subscribe();
    b.camera.inject(CameraFault::DropFrames(2));
    let (sink, frames) = channel_sink();
    b.camera.start(sink).unwrap();
    for k in 0..3 {
        b.step_to(after(t.interval, k).saturating_add(t.span()));
    }
    let frame = frames.recv_timeout(NET).expect("the third frame");
    assert_eq!((frame.meta().seq, frame.meta().dropped_before), (2, 2));
    b.camera.stop().unwrap();
    assert_eq!(frames.try_recv().unwrap_err(), TryRecvError::Disconnected);
    assert_eq!(b.camera.lost(), 2);
    let one = CameraEvent::Dropped {
        count: 1,
        reason: DropReason::Missed,
    };
    assert_eq!(said(&events, dropped), [one.clone(), one]);
}

// Its faults.

#[test]
fn a_stalled_stream_gives_nothing_and_loses_nothing_until_it_goes_on() {
    let b = Bench::new(&small());
    let t = b.camera.timing().unwrap();
    let events = b.camera.subscribe();
    let (sink, frames) = channel_sink();
    b.camera.start(sink).unwrap();
    b.step_to(after(t.interval, 0).saturating_add(t.span()));
    frames.recv_timeout(NET).expect("a frame");
    b.camera.inject(CameraFault::Stall);
    // It sees the stall before its next frame or as the frame begins: either way, no frame.
    b.step_to(after(t.interval, 1).saturating_add(t.span()));
    until(|| b.camera.is_stalled());
    b.clock.advance(t.interval * 10);
    assert_eq!(frames.try_recv().unwrap_err(), TryRecvError::Empty);
    assert!(b.camera.is_streaming() && b.camera.is_stalled());
    let resumed = b.clock.now();
    b.camera.inject(CameraFault::Resume);
    until(|| !b.camera.is_stalled());
    b.step_to(resumed.saturating_add(t.span()));
    let frame = frames.recv_timeout(NET).expect("a frame once it goes on");
    let meta = frame.meta();
    assert_eq!(
        (meta.seq, meta.dropped_before, meta.exposure_start.mono),
        (1, 0, resumed)
    );
    b.camera.stop().unwrap();
    assert_eq!(b.camera.lost(), 0);
    let failed =
        |e: &CameraEvent| matches!(e, CameraEvent::Dropped { .. } | CameraEvent::Error { .. });
    assert!(said(&events, failed).is_empty());
}

#[test]
fn a_stalled_stream_stops_when_told() {
    within(NET, || {
        let b = Bench::new(&small());
        b.camera.inject(CameraFault::Stall);
        let (sink, frames) = channel_sink();
        b.camera.start(sink.clone()).unwrap();
        until(|| b.camera.is_stalled());
        b.camera.stop().unwrap();
        assert!(!b.camera.is_streaming() && !b.camera.is_stalled());
        assert_eq!(Arc::strong_count(&sink), 1, "it holds no sink once stopped");
        assert_eq!(frames.try_recv().unwrap_err(), TryRecvError::Empty);
    });
}

#[test]
fn a_disconnected_camera_refuses_and_gives_nothing_until_it_is_back() {
    let b = Bench::new(&small());
    let t = b.camera.timing().unwrap();
    let events = b.camera.subscribe();
    let (sink, frames) = channel_sink();
    b.camera.start(sink).unwrap();
    let end = |k: u32| after(t.interval, k).saturating_add(t.span());
    b.step_to(end(0));
    frames.recv_timeout(NET).expect("a frame");
    b.camera.inject(CameraFault::Disconnect);
    b.camera.inject(CameraFault::Disconnect);
    let refused = [
        kind(b.camera.configure(&b.camera.config())),
        kind(b.camera.trigger()),
        kind(b.camera.start(channel_sink().0)),
        kind(b.camera.wait(NET, &Cancel::new())),
    ];
    assert_eq!(refused, [ErrorKind::Hardware; 4]);
    for k in 1..3 {
        b.step_to(end(k));
    }
    // It waits for its next frame, having given none since.
    assert!(b.clock.wait_for_waiters(1, NET));
    assert_eq!(frames.try_recv().unwrap_err(), TryRecvError::Empty);
    b.camera.inject(CameraFault::Reconnect);
    b.step_to(end(3));
    let frame = frames.recv_timeout(NET).expect("a frame once it is back");
    assert_eq!((frame.meta().seq, frame.meta().dropped_before), (1, 0));
    b.camera.stop().unwrap();
    let link = |e: &CameraEvent| {
        matches!(
            e,
            CameraEvent::Disconnected { .. }
                | CameraEvent::Reconnected { .. }
                | CameraEvent::Dropped { .. }
        )
    };
    let link = said(&events, link);
    assert!(
        matches!(
            link[..],
            [
                CameraEvent::Disconnected { .. },
                CameraEvent::Reconnected { .. }
            ]
        ),
        "{link:?}"
    );
    // A snap is refused while it is gone.
    b.camera.inject(CameraFault::Disconnect);
    assert_eq!(
        kind(b.camera.snap(NET, &Cancel::new())),
        ErrorKind::Hardware
    );
}

// What it draws.

#[test]
fn a_snap_at_the_defaults_is_the_whole_sensor_in_focus_through_its_own_objective() {
    let b = Bench::new(&SimCameraSettings::default());
    let frame = b.snap();
    let layout = frame.layout();
    assert_eq!(
        (layout.width, layout.height, layout.format),
        (
            1_600,
            1_200,
            PixelFormat::Bayer16 {
                pattern: BayerPattern::Rggb,
                significant_bits: 12
            }
        )
    );
    let c = counts(&frame);
    assert!(c.iter().all(|&v| v <= 4_095.0), "12 bits");
    // Mostly glass between the blobs, lit to about 1,650 counts above black on green.
    let m = mean(&c);
    assert!(m > BLACK + 500.0 && m < 4_095.0, "{m}");
    let truth = b.camera.truth().unwrap();
    assert!((truth.in_focus_z - 0.25).abs() < 1e-12, "{truth:?}");
    assert!((truth.view.pixel - 0.24).abs() < 1e-12);
}

#[test]
fn the_image_moves_back_by_the_pixels_the_stage_moves() {
    let b = Bench::new(&tissue());
    b.to(1_000.0, 1_000.0, 2.0);
    let here = tiles(&b.snap());
    // 8 pixels right and 4 down, at 0.24 µm a pixel: the image moves 8 left and 4 up, which is
    // 4 and 2 of the mosaic's tiles.
    b.to(1_000.0 + 8.0 * 0.24, 1_000.0 + 4.0 * 0.24, 2.0);
    let there = tiles(&b.snap());
    assert_eq!(shift(&here, &there, 6), (4, 2));
    b.to(1_000.0 - 6.0 * 0.24, 1_000.0, 2.0);
    let back = tiles(&b.snap());
    assert_eq!(shift(&here, &back, 6), (-3, 0));
}

#[test]
fn the_sharpness_peaks_at_the_true_focal_height() {
    // An even light, so that only the specimen varies across the frame.
    let even = SimCameraSettings {
        width: 192,
        height: 128,
        magnification: 20.0,
        numerical_aperture: 0.42,
        focus_z_um: 100.0,
        vignetting: 0.0,
        light_unevenness: 0.0,
        ..small()
    };
    let thin = SimCameraSettings {
        specimen: SpecimenConfig::Blobs(BlobConfig {
            density: 20_000.0,
            radius: [1.0, 3.0],
            ..BlobConfig::default()
        }),
        ..even.clone()
    };
    let thick = SimCameraSettings {
        width: 384,
        height: 256,
        specimen: SpecimenConfig::Tissue(TissueConfig::default()),
        ..even
    };
    for (settings, step) in [(thin, 1.0), (thick, 1.0)] {
        let b = Bench::new(&settings);
        b.to(1_200.0, 1_100.0, 100.0);
        let focus = b.camera.truth().unwrap().in_focus_z;
        let heights: Vec<f64> = (-4..=4).map(|k| focus + f64::from(k) * step).collect();
        let sharp: Vec<f64> = (heights.iter())
            .map(|&z| {
                b.to(1_200.0, 1_100.0, z);
                sharpness(&tiles(&b.snap()))
            })
            .collect();
        let best = (0..sharp.len())
            .max_by(|&i, &j| sharp[i].total_cmp(&sharp[j]))
            .unwrap();
        assert_eq!(
            heights[best],
            focus,
            "{:?}: {heights:?} {sharp:?}",
            settings.specimen.kind()
        );
    }
}

#[test]
fn the_formats_carry_the_same_light_in_their_bits() {
    let b = Bench::new(&glass());
    let caps = b.camera.capabilities();
    let mut means = Vec::new();
    for f in &caps.modes[0].formats {
        let config = CameraConfig {
            format: f.format,
            ..caps.default_config()
        };
        b.camera.configure(&config).unwrap();
        means.push(mean(&counts(&b.snap())));
    }
    let [twelve, sixteen, eight] = means[..] else {
        panic!("three formats")
    };
    assert!((sixteen / twelve - 16.0).abs() < 0.05, "{means:?}");
    assert!((eight * 16.0 / twelve - 1.0).abs() < 0.02, "{means:?}");
}

#[test]
fn binning_sums_or_averages_the_sites_and_the_gain_scales_the_counts() {
    let b = Bench::new(&glass());
    let caps = b.camera.capabilities();
    let short = CameraConfig {
        exposure: Duration::from_millis(2),
        ..caps.default_config()
    };
    let signal = |config: &CameraConfig| {
        b.camera.configure(config).unwrap();
        mean(&counts(&b.snap())) - BLACK
    };
    let one = signal(&short);
    let two = Binning { x: 2, y: 2 };
    let summed = signal(&CameraConfig {
        binning: two,
        ..short.clone()
    });
    let averaged = signal(&CameraConfig {
        binning: two,
        binning_mode: BinningMode::Average,
        ..short.clone()
    });
    let gained = signal(&CameraConfig {
        gain: Some(2.0),
        ..short.clone()
    });
    assert!((summed / one - 4.0).abs() < 0.1, "{one} {summed}");
    assert!((averaged / one - 1.0).abs() < 0.03, "{one} {averaged}");
    assert!((gained / one - 2.0).abs() < 0.05, "{one} {gained}");
    // A binned mode sees pixels twice the size, through the same objective.
    b.camera
        .configure(&CameraConfig {
            mode: 1,
            ..caps.default_config()
        })
        .unwrap();
    let truth = b.camera.truth().unwrap();
    assert!((truth.view.pixel - 0.48).abs() < 1e-12);
    assert_eq!((truth.view.width, truth.view.height), (48, 32));
}

#[test]
fn a_region_of_the_sensor_is_framed_where_it_lies() {
    let b = Bench::new(&tissue());
    let caps = b.camera.capabilities();
    let roi = Rect::new(16, 8, 32, 32);
    let config = CameraConfig {
        roi: Some(roi),
        ..caps.default_config()
    };
    b.camera.configure(&config).unwrap();
    let frame = b.snap();
    assert_eq!((frame.layout().width, frame.layout().height), (32, 32));
    assert_eq!(frame.meta().roi, roi);
    let truth = b.camera.truth().unwrap();
    // The sensor's middle, at site (48, 32), looks at the stage; the region begins 32 sites
    // left of it and 24 up.
    let p = 0.24;
    assert!(
        (truth.view.origin.x - (-32.0 * p)).abs() < 1e-9,
        "{truth:?}"
    );
    assert!(
        (truth.view.origin.y - (-24.0 * p)).abs() < 1e-9,
        "{truth:?}"
    );
}

#[test]
fn the_slide_taken_off_leaves_the_light_and_its_noise_can_be_set() {
    let b = Bench::new(&tissue());
    let on = mean(&counts(&b.snap()));
    b.camera.set_specimen(None);
    assert!(b.camera.specimen().is_none());
    let off = mean(&counts(&b.snap()));
    assert!(off > on, "tissue takes light: {on} {off}");
    let dark = Bench::new(&SimCameraSettings {
        light_intensity: 0.0,
        ..small()
    });
    let spread = |noise: f32| {
        dark.camera.set_noise(noise).unwrap();
        deviation(&counts(&dark.snap()))
    };
    let (none, some, most) = (spread(0.0), spread(1.0), spread(MOST_NOISE));
    assert_eq!(none, 0.0, "with no noise, a dark frame is its black level");
    assert!(some > 0.3 && most > 5.0 * some, "{some} {most}");
    assert_eq!(
        kind(dark.camera.set_noise(-1.0)),
        ErrorKind::InvalidArgument
    );
    assert_eq!(
        kind(dark.camera.set_noise(11.0)),
        ErrorKind::InvalidArgument
    );
    assert_eq!(dark.camera.noise(), MOST_NOISE);
}

// Through the instrument's devices.

#[test]
fn the_objective_in_place_sets_the_field_and_none_darkens_it() {
    let clock = ManualClock::default();
    let turret = Arc::new(FakeTurret::new(Arc::new(clock.clone())));
    let b = Bench::on(clock, &tissue(), Some(turret.clone()), None);
    let truth = b.camera.truth().unwrap();
    assert_eq!(truth.optics.map(|o| o.magnification), Some(5.0));
    assert!((truth.view.pixel - 0.48).abs() < 1e-12);
    let lit = mean(&counts(&b.snap()));
    turret.select("20x").unwrap();
    assert_eq!(b.camera.truth().unwrap().optics, None);
    // The turret waits on the clock too, until its turn ends.
    let turning = mean(&counts(&b.snap_among(1)));
    assert!(lit > BLACK + 300.0, "{lit}");
    assert!(turning < BLACK + 2.0, "dark while it turns: {turning}");
    b.clock.advance(TURN);
    let truth = b.camera.truth().unwrap();
    let optics = truth.optics.expect("in place");
    assert_eq!(
        (optics.magnification, optics.numerical_aperture),
        (20.0, 0.42)
    );
    assert_eq!(optics.vignetting, Optics::default().vignetting);
    assert!((truth.view.pixel - 0.12).abs() < 1e-12);
}

#[test]
fn the_light_is_the_illuminations_channel_as_it_is_set() {
    let clock = ManualClock::default();
    let light = Arc::new(FakeIllumination::new(Arc::new(clock.clone())));
    let channel = "transmitted";
    let rig_light: Arc<dyn Illumination> = light.clone();
    let b = Bench::on(clock, &glass(), None, Some((rig_light, channel.into())));
    let set = |level: f64, kelvin: f64| {
        let state = LightState {
            on: true,
            level,
            colour_temperature_k: Some(kelvin),
        };
        light.set(channel, state).unwrap();
        b.snap()
    };
    let off = mean(&counts(&b.snap()));
    assert!(off < BLACK + 2.0, "the fake's light starts off: {off}");
    let full = mean(&counts(&set(1.0, 3_200.0))) - BLACK;
    let half = mean(&counts(&set(0.5, 3_200.0))) - BLACK;
    assert!((half / full - 0.5).abs() < 0.02, "{full} {half}");
    // Warmer light is redder: red sites over blue ones.
    let red_over_blue = |frame: Frame| {
        let (v, w) = (counts(&frame), frame.layout().width as usize);
        let (mut red, mut blue) = (0.0, 0.0);
        for (k, value) in v.iter().enumerate() {
            match (k % w % 2, k / w % 2) {
                (0, 0) => red += value - BLACK,
                (1, 1) => blue += value - BLACK,
                _ => {}
            }
        }
        red / blue
    };
    let warm = red_over_blue(set(1.0, 2_700.0));
    let cool = red_over_blue(set(1.0, 6_500.0));
    assert!(warm > 1.5 * cool, "{warm} {cool}");
    let named = VirtualCamera::new(
        Arc::new(ManualClock::default()),
        Rig {
            light: Some((light.clone(), "ultraviolet".into())),
            ..Rig::stage(b.stage.clone())
        },
        &glass(),
    );
    assert_eq!(kind(named), ErrorKind::NotFound);
}

// Its truth.

#[test]
fn the_truth_is_where_the_stage_is_what_the_frame_holds_and_where_it_is_in_focus() {
    let tilted = TissueConfig {
        surface: Surface {
            tilt: [10.0, 0.0],
            ..Surface::FLAT
        },
        ..TissueConfig::default()
    };
    let settings = SimCameraSettings {
        width: 1_024,
        height: 768,
        focus_z_um: 998.0,
        specimen: SpecimenConfig::Tissue(tilted),
        ..small()
    };
    let b = Bench::new(&settings);
    b.to(1_200.0, 1_100.0, 1_000.0);
    let truth = b.camera.truth().unwrap();
    assert_eq!(
        truth.stage,
        StagePos::new(Um(1_200.0), Um(1_100.0), Um(1_000.0))
    );
    assert_eq!(truth.optics, Some(Optics::default()));
    assert_eq!(truth.focal_plane, 2.0);
    // 998 µm, then the slide 10 µm a mm higher at 1.2 mm, then half the section's 4 µm.
    assert!((truth.in_focus_z - 1_012.0).abs() < 1e-9, "{truth:?}");
    let p = 0.24;
    assert!((truth.view.pixel - p).abs() < 1e-12);
    assert!((truth.view.origin.x - (1_200.0 - 512.0 * p)).abs() < 1e-9);
    assert!((truth.view.origin.y - (1_100.0 - 384.0 * p)).abs() < 1e-9);
    assert!(!truth.nuclei.is_empty(), "a section's nuclei");
    b.camera.set_specimen(None);
    let bare = b.camera.truth().unwrap();
    assert!(bare.nuclei.is_empty());
    assert_eq!(bare.in_focus_z, 998.0);
}

// Its conditions, for calibration to find (P3.08).

#[test]
fn every_condition_is_off_by_default() {
    assert!(SimCameraSettings::default().conditions().is_none());
    assert!(Conditions::NONE.is_none() && Conditions::default() == Conditions::NONE);
    let b = Bench::new(&small());
    assert!(b.camera.conditions().is_none());
    // Each turned on is a condition.
    let on = [
        SimCameraSettings {
            mount_rotation_deg: 0.6,
            ..small()
        },
        SimCameraSettings {
            mount_flipped: true,
            ..small()
        },
        SimCameraSettings {
            magnification_factor: 0.988,
            ..small()
        },
        SimCameraSettings {
            fixed_response: 0.01,
            ..small()
        },
        SimCameraSettings {
            hot_fraction: 2e-4,
            ..small()
        },
        SimCameraSettings {
            crosstalk: crate::provider::COLOUR_SENSOR,
            ..small()
        },
        SimCameraSettings {
            optics_dust: 1,
            ..small()
        },
        SimCameraSettings {
            slide_dust_per_mm2: 1.0,
            ..small()
        },
        SimCameraSettings {
            focus_drift_um_min: -0.5,
            ..small()
        },
    ];
    for settings in on {
        assert!(!settings.conditions().is_none(), "{settings:?}");
    }
    let truth = b.camera.truth().unwrap();
    assert_eq!((truth.mount, truth.focus_drift), (Mount::UPRIGHT, 0.0));
    b.clock.advance(Duration::from_secs(3_600));
    assert_eq!(b.camera.truth().unwrap().focus_drift, 0.0, "no drift");
    assert_eq!(b.camera.own(), (small().optics(), small().light()));
}

#[test]
fn the_mount_turns_and_mirrors_the_way_the_image_moves_with_the_stage() {
    // As `the_image_moves_back_by_the_pixels_the_stage_moves`, upright: the stage 8 pixels
    // right moves the image 8 left. Turned a quarter, the image moves 8 down; mirrored, 8
    // right.
    for (degrees, flipped, moved) in [
        (0.0, false, (4, 0)),
        (90.0, false, (0, -4)),
        (0.0, true, (-4, 0)),
    ] {
        let settings = SimCameraSettings {
            mount_rotation_deg: degrees,
            mount_flipped: flipped,
            ..tissue()
        };
        let b = Bench::new(&settings);
        b.to(1_000.0, 1_000.0, 2.0);
        let here = tiles(&b.snap());
        b.to(1_000.0 + 8.0 * 0.24, 1_000.0, 2.0);
        let there = tiles(&b.snap());
        assert_eq!(
            shift(&here, &there, 6),
            moved,
            "{degrees}°, mirrored {flipped}"
        );
        assert_eq!(
            b.camera.truth().unwrap().mount,
            Mount {
                rotation_deg: degrees,
                flipped
            }
        );
    }
}

#[test]
fn the_true_magnification_is_every_objectives_and_the_truth_says_so() {
    let settings = SimCameraSettings {
        magnification_factor: 0.988,
        ..glass()
    };
    let b = Bench::new(&settings);
    let truth = b.camera.truth().unwrap();
    let optics = truth.optics.unwrap();
    assert!((optics.magnification - 9.88).abs() < 1e-12, "{optics:?}");
    assert!((truth.view.pixel - 0.24 / 0.988).abs() < 1e-12);
    let clock = ManualClock::default();
    let shared: Arc<dyn Clock> = Arc::new(clock.clone());
    let turret: Arc<dyn ObjectiveTurret> = Arc::new(FakeTurret::new(shared));
    let through = Bench::on(clock, &settings, Some(turret), None);
    let optics = through.camera.truth().unwrap().optics.unwrap();
    assert!(
        (optics.magnification - 5.0 * 0.988).abs() < 1e-12,
        "the turret's, truly"
    );
}

#[test]
fn a_fixed_pattern_is_the_same_in_every_frame_and_as_wide_as_set() {
    // No noise and no light: the counts are the black level and the pattern alone.
    let dark = SimCameraSettings {
        noise: 0.0,
        light_intensity: 0.0,
        ..glass()
    };
    let b = Bench::new(&dark);
    assert!(
        counts(&b.snap()).iter().all(|&c| c == BLACK),
        "no pattern by default"
    );
    let patterned = SimCameraSettings {
        fixed_offset_e: 30.0,
        ..dark
    };
    let b = Bench::new(&patterned);
    let (first, second) = (counts(&b.snap()), counts(&b.snap()));
    assert_eq!(first, second, "the same in every frame");
    // 30 e⁻ at 3.76 e⁻ a count: 8 counts, and a little for the rounding.
    let spread = deviation(&first);
    assert!((spread - 30.0 / 3.76).abs() < 0.8, "{spread}");
    assert_eq!(b.camera.conditions().fixed.offset, 30.0);
}

#[test]
fn the_crosstalk_mixes_the_light_each_colour_sees() {
    let even = SimCameraSettings {
        noise: 0.0,
        light_unevenness: 0.0,
        vignetting: 0.0,
        ..glass()
    };
    // Each colour's mean above black, over the RGGB mosaic.
    let colours = |settings: &SimCameraSettings| {
        let b = Bench::new(settings);
        let frame = b.snap();
        let (w, c) = (frame.layout().width as usize, counts(&frame));
        let at = |dx: usize, dy: usize| {
            let v: Vec<f64> = (c.iter().enumerate())
                .filter(|(k, _)| (k % w) % 2 == dx && (k / w) % 2 == dy)
                .map(|(_, v)| v - BLACK)
                .collect();
            mean(&v)
        };
        [at(0, 0), at(1, 0), at(1, 1)]
    };
    let ideal = colours(&even);
    let mixed = colours(&SimCameraSettings {
        crosstalk: crate::provider::COLOUR_SENSOR,
        ..even
    });
    // Each colour sees its row of the matrix of the light's red, green and blue, which the
    // ideal sensor sees each through its own quantum efficiency.
    let qe = SensorModel::default().quantum_efficiency;
    let light = ideal
        .iter()
        .zip(qe)
        .map(|(v, q)| v / f64::from(q))
        .collect::<Vec<_>>();
    for (c, row) in crate::provider::COLOUR_SENSOR.iter().enumerate() {
        let want = f64::from(qe[c]) * (0..3).map(|k| f64::from(row[k]) * light[k]).sum::<f64>();
        assert!(
            (mixed[c] / want - 1.0).abs() < 0.01,
            "colour {c}: {} against {want}",
            mixed[c]
        );
    }
}

/// Each tile of 2 × 2 sites' counts over the clean frame's, within `radius` sites of `centre`
/// on the sensor: their mean, and the mean of the shade `shade` gives each tile's middle.
fn shaded(
    (dusty, w, _): &Image,
    (clean, _, _): &Image,
    centre: (f64, f64),
    radius: f64,
    shade: impl Fn(f64, f64) -> f64,
) -> (f64, f64) {
    let (mut seen, mut want, mut n) = (0.0, 0.0, 0.0);
    for (k, (d, c)) in dusty.iter().zip(clean).enumerate() {
        let (x, y) = (2.0 * (k % w) as f64 + 1.0, 2.0 * (k / w) as f64 + 1.0);
        if (x - centre.0).hypot(y - centre.1) <= radius {
            seen += d / c;
            want += shade(x, y);
            n += 1.0;
        }
    }
    assert!(n >= 8.0, "{n} tiles about {centre:?}");
    (seen / n, want / n)
}

/// A sensor of 512 × 384 sites over clear glass, lit evenly, without the sensor's own noise.
fn dusty_glass() -> SimCameraSettings {
    SimCameraSettings {
        width: 512,
        height: 384,
        noise: 0.0,
        light_unevenness: 0.0,
        vignetting: 0.0,
        ..glass()
    }
}

#[test]
fn the_dust_on_the_optics_stays_in_the_image_wherever_the_stage_is() {
    let clean = Bench::new(&dusty_glass());
    let b = Bench::new(&SimCameraSettings {
        optics_dust: 6,
        ..dusty_glass()
    });
    let specks = b.camera.conditions().optics_dust.clone();
    assert_eq!(specks.len(), 6);
    // Those whose shadows lie within the frame.
    let inside: Vec<_> = (specks.iter())
        .filter(|s| {
            let (x, y, r) = (s.centre.0, s.centre.1, s.radius);
            x > r && y > r && x + r < 512.0 && y + r < 384.0
        })
        .collect();
    assert!(!inside.is_empty(), "{specks:?}");
    for at in [(0.0, 0.0), (700.0, 300.0)] {
        clean.to(at.0, at.1, 0.0);
        b.to(at.0, at.1, 0.0);
        let (dusty, bare) = (tiles(&b.snap()), tiles(&clean.snap()));
        for s in &inside {
            let centre = (f64::from(s.centre.0), f64::from(s.centre.1));
            let (seen, want) = shaded(&dusty, &bare, centre, f64::from(s.radius), |x, y| {
                f64::from(crate::dust::shade(&specks, (x as f32, y as f32)))
            });
            assert!(want < 1.0 - 0.3 * f64::from(s.depth), "{s:?}: {want}");
            assert!(
                (seen - want).abs() < 0.01,
                "{at:?}, {s:?}: {seen} against {want}"
            );
        }
    }
}

/// Each tile's share of the clean frame's light.
fn ratio((dusty, w, h): &Image, (clean, _, _): &Image) -> Image {
    (
        dusty.iter().zip(clean).map(|(d, c)| d / c).collect(),
        *w,
        *h,
    )
}

#[test]
fn the_dust_on_the_slide_moves_with_it() {
    let clean = Bench::new(&dusty_glass());
    let b = Bench::new(&SimCameraSettings {
        slide_dust_per_mm2: 100.0,
        ..dusty_glass()
    });
    let dust = b.camera.conditions().slide_dust;
    assert_eq!(
        dust,
        SlideDust {
            seed: 1,
            density: 100.0
        }
    );
    let p = 0.24;
    // At 100 a mm², the frame's 0.12 × 0.09 mm holds one speck or two: a place it holds
    // three whose shadows are within it.
    let within = |at: (f64, f64)| {
        let corner = PointUm::new(at.0 - 256.0 * p, at.1 - 192.0 * p);
        let far = PointUm::new(at.0 + 256.0 * p, at.1 + 192.0 * p);
        let specks = dust.specks(&Area::new(corner, far), p);
        let inside: Vec<_> = (specks.iter().copied())
            .filter(|s| {
                let reach = 2.0 * f64::from(s.radius) + 10.0 * p;
                s.centre.x - reach > corner.x
                    && s.centre.y - reach > corner.y
                    && s.centre.x + reach < far.x
                    && s.centre.y + reach < far.y
            })
            .collect();
        (specks, inside)
    };
    let at = (0..400)
        .map(|k| (f64::from(k % 20) * 150.0, f64::from(k / 20) * 150.0))
        .find(|&at| within(at).1.len() >= 3)
        .expect("a dusty place");
    let (specks, inside) = within(at);
    clean.to(at.0, at.1, 0.0);
    b.to(at.0, at.1, 0.0);
    let here = ratio(&tiles(&b.snap()), &tiles(&clean.snap()));
    // Each speck's shadow where the truth says, within twice its radius: as dark as its
    // shadow, the frame's pixels and the objective's blur spreading it a little.
    for s in &inside {
        let site = (
            (s.centre.x - at.0) / p + 256.0,
            (s.centre.y - at.1) / p + 192.0,
        );
        let r = 2.0 * f64::from(s.radius) / p;
        let (seen, want) = shaded(&tiles(&b.snap()), &tiles(&clean.snap()), site, r, |x, y| {
            let (sx, sy) = (at.0 + (x - 256.0) * p, at.1 + (y - 192.0) * p);
            let one = |s: &tetera_sim_sample::dust::Speck| {
                f64::from(s.through(sx - s.centre.x, sy - s.centre.y, 2.0 * p))
            };
            specks.iter().map(one).product()
        });
        assert!(want < 0.95, "{s:?}: {want}");
        assert!((seen - want).abs() < 0.02, "{s:?}: {seen} against {want}");
    }
    // The stage 8 pixels right and 4 down: the shadows move back with the slide, 4 tiles
    // left and 2 up, as its specimen would.
    clean.to(at.0 + 8.0 * p, at.1 + 4.0 * p, 0.0);
    b.to(at.0 + 8.0 * p, at.1 + 4.0 * p, 0.0);
    let there = ratio(&tiles(&b.snap()), &tiles(&clean.snap()));
    assert_eq!(shift(&here, &there, 6), (4, 2));
}

#[test]
fn the_focus_drifts_on_the_clock_and_the_truth_follows_it() {
    let settings = SimCameraSettings {
        width: 192,
        height: 128,
        magnification: 20.0,
        numerical_aperture: 0.42,
        vignetting: 0.0,
        light_unevenness: 0.0,
        focus_drift_um_min: 2.0,
        specimen: SpecimenConfig::Blobs(BlobConfig {
            density: 20_000.0,
            radius: [1.0, 3.0],
            ..BlobConfig::default()
        }),
        ..small()
    };
    let b = Bench::new(&settings);
    b.to(1_200.0, 1_100.0, 0.0);
    let focus = b.camera.truth().unwrap().in_focus_z;
    b.to(1_200.0, 1_100.0, focus);
    let start = b.camera.truth().unwrap();
    assert!(start.focal_plane.abs() < 2.0, "{start:?}");
    let sharp = sharpness(&tiles(&b.snap()));
    // Three minutes on: the focus has risen 6 µm, and a frame where it was is soft.
    b.clock.advance(Duration::from_secs(180));
    let later = b.camera.truth().unwrap();
    assert!((later.focus_drift - 6.0).abs() < 0.01, "{later:?}");
    assert!((later.in_focus_z - start.in_focus_z - 6.0).abs() < 0.01);
    assert!((start.focal_plane - later.focal_plane - 6.0).abs() < 0.01);
    let soft = sharpness(&tiles(&b.snap()));
    assert!(soft < 0.5 * sharp, "{soft} against {sharp}");
    b.to(1_200.0, 1_100.0, later.in_focus_z);
    let again = sharpness(&tiles(&b.snap()));
    assert!(again > 0.8 * sharp, "{again} against {sharp}");
}

// On a simulated stage, where its carriage truly is (P3.08).

/// A snap by `camera` on `clock`, the clock stepped through its exposure and read-out.
fn snap_on(camera: &VirtualCamera, clock: &ManualClock) -> Frame {
    let span = camera.timing().expect("its timing").span();
    std::thread::scope(|s| {
        let shot = s.spawn(|| camera.snap(NET, &Cancel::new()));
        assert!(clock.wait_for_waiters(1, NET), "a snap waits on its clock");
        clock.advance(span);
        shot.join().expect("the snap").expect("a frame")
    })
}

/// Tissue, a pixel of 0.3125 µm on the slide: a step of the simulated stage's moves the image
/// a pixel.
fn on_a_carriage() -> SimCameraSettings {
    SimCameraSettings {
        magnification: 7.68,
        numerical_aperture: 0.2,
        ..tissue()
    }
}

/// A simulated stage's configuration, homing and starting at (1000, 1000, 2.5) µm, as
/// `change` changes it.
fn carriage(change: &dyn Fn(&mut VirtualStageConfig)) -> VirtualStageConfig {
    let home = StagePos::new(Um(1_000.0), Um(1_000.0), Um(2.5));
    let mut config = VirtualStageConfig {
        home,
        start: home,
        ..VirtualStageConfig::default()
    };
    change(&mut config);
    config
}

/// Moves `stage`, on `clock`, to (`x`, `y`) in focus, and waits until it is there.
fn to(stage: &VirtualStage, clock: &ManualClock, x: f64, y: f64) {
    (stage.move_to(StagePos::new(Um(x), Um(y), Um(2.5)), None)).unwrap();
    clock.advance(Duration::from_secs(5));
    stage.wait(NET, &Cancel::new()).unwrap();
}

#[test]
fn on_a_simulated_stage_it_images_where_the_carriage_truly_is() {
    let settings = on_a_carriage();
    // The camera on one clock, the stage on its own, so that the stage's moves take no
    // frame's time and smear nothing.
    let rig = |config: VirtualStageConfig| {
        let (camera_clock, stage_clock) = (ManualClock::default(), ManualClock::default());
        let stage = Arc::new(VirtualStage::new(Arc::new(stage_clock.clone()), config).unwrap());
        let camera = VirtualCamera::new(
            Arc::new(camera_clock.clone()),
            Rig::stage(stage.clone()),
            &settings,
        )
        .unwrap();
        (camera, camera_clock, stage, stage_clock)
    };
    // x runs the other way about its home, and y's end of travel is 8 steps on from it.
    let (camera, clock, stage, stage_clock) = rig(carriage(&|c| {
        c.axes[0].reversed = true;
        c.axes[1].end = Some(tetera_hal::span::Span {
            min: -1_000.0,
            max: 1_002.5,
        });
    }));
    let here = tiles(&snap_on(&camera, &clock));
    // 8 steps on in x: the slide truly goes the other way, and the image with it.
    to(&stage, &stage_clock, 1_002.5, 1_000.0);
    assert_eq!(camera.truth().unwrap().stage.x, Um(997.5));
    assert_eq!(shift(&here, &tiles(&snap_on(&camera, &clock)), 6), (-4, 0));
    // 8 steps on in y, to its end: the image moves up, as y's own way.
    to(&stage, &stage_clock, 1_000.0, 1_002.5);
    let at_end = tiles(&snap_on(&camera, &clock));
    assert_eq!(shift(&here, &at_end, 6), (0, 4));
    // 8 more: its motors count on, its carriage stays, and so does the image.
    to(&stage, &stage_clock, 1_000.0, 1_005.0);
    assert_eq!(stage.reading().unwrap().position.y, Um(1_005.0));
    assert_eq!(camera.truth().unwrap().stage.y, Um(1_002.5));
    assert_eq!(shift(&at_end, &tiles(&snap_on(&camera, &clock)), 6), (0, 0));
    // Creeping 2.5 µm a minute in y, still: a minute on, the image has moved 8 pixels up.
    let (camera, clock, _stage, stage_clock) = rig(carriage(&|c| c.axes[1].creep_um_min = 2.5));
    let before = tiles(&snap_on(&camera, &clock));
    stage_clock.advance(Duration::from_secs(60));
    assert_eq!(shift(&before, &tiles(&snap_on(&camera, &clock)), 6), (0, 4));
    // x the other way and the camera turned a quarter and mirrored, together: a move d of the
    // stage moves the image -(1/p)·M⁻¹·D·d, M = R(90°)·F = [[0, -1], [-1, 0]] its own
    // inverse and D = diag(-1, 1): 8 steps on in x move it 8 pixels up.
    let mounted = SimCameraSettings {
        mount_rotation_deg: 90.0,
        mount_flipped: true,
        ..settings.clone()
    };
    let (camera_clock, stage_clock) = (ManualClock::default(), ManualClock::default());
    let config = carriage(&|c| c.axes[0].reversed = true);
    let stage = Arc::new(VirtualStage::new(Arc::new(stage_clock.clone()), config).unwrap());
    let camera = VirtualCamera::new(
        Arc::new(camera_clock.clone()),
        Rig::stage(stage.clone()),
        &mounted,
    )
    .unwrap();
    let here = tiles(&snap_on(&camera, &camera_clock));
    to(&stage, &stage_clock, 1_002.5, 1_000.0);
    assert_eq!(
        shift(&here, &tiles(&snap_on(&camera, &camera_clock)), 6),
        (0, 4)
    );
}

/// A stage of a library's, as the camera meets one that isn't the simulator's, as grblHAL's
/// driver is: the simulated stage within, each call passed on to it, but of a type of its own,
/// so that the camera finds no simulated stage behind it.
struct Library(Arc<VirtualStage>);

impl Stage for Library {
    fn capabilities(&self) -> StageCapabilities {
        self.0.capabilities()
    }

    fn reading(&self) -> Result<StageReading> {
        self.0.reading()
    }

    fn move_to(&self, target: StagePos, speed: Option<f64>) -> Result<()> {
        self.0.move_to(target, speed)
    }

    fn jog(&self, velocity: Velocity) -> Result<()> {
        self.0.jog(velocity)
    }

    fn stop_jog(&self) -> Result<()> {
        self.0.stop_jog()
    }

    fn halt(&self) -> Result<()> {
        self.0.halt()
    }

    fn home(&self) -> Result<()> {
        self.0.home()
    }

    fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<StageReading> {
        self.0.wait(timeout, cancel)
    }

    fn backlash(&self) -> Backlash {
        self.0.backlash()
    }

    fn set_backlash(&self, backlash: Backlash) -> Result<()> {
        self.0.set_backlash(backlash)
    }

    fn subscribe(&self) -> Receiver<StageEvent> {
        self.0.subscribe()
    }
}

#[test]
fn on_any_other_stage_it_images_where_the_stage_reads() {
    // x runs the other way within, so that where the stage reads and where its carriage is
    // part as it moves.
    let (camera_clock, stage_clock) = (ManualClock::default(), ManualClock::default());
    let config = carriage(&|c| c.axes[0].reversed = true);
    let stage = Arc::new(VirtualStage::new(Arc::new(stage_clock.clone()), config).unwrap());
    let camera = VirtualCamera::new(
        Arc::new(camera_clock.clone()),
        Rig::stage(Arc::new(Library(stage.clone()))),
        &on_a_carriage(),
    )
    .unwrap();
    let here = tiles(&snap_on(&camera, &camera_clock));
    to(&stage, &stage_clock, 1_002.5, 1_000.0);
    // 8 steps on in x: the camera images where the stage reads, and the image moves as x's
    // own way, though the carriage truly went 8 steps back.
    assert_eq!(stage.truth().position.x, Um(997.5));
    assert_eq!(
        camera.truth().unwrap().stage,
        stage.reading().unwrap().position
    );
    assert_eq!(
        shift(&here, &tiles(&snap_on(&camera, &camera_clock)), 6),
        (4, 0)
    );
}
