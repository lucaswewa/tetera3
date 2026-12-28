//! The camera's contract suite (ADR-0008): what every [`Camera`] must do, as checks that
//! panic with what went wrong. The fake runs it here, the simulated camera (P1.13) and the
//! drivers (M2) in their own tests.
//!
//! The suite never waits a fixed time. A check that something comes waits for it, failing
//! past the safety net it is given, `net`: [`WAIT`](super::WAIT) for a camera that keeps its
//! rules, more for one whose frames take longer, and less for one flawed on purpose, so that
//! its test fails without waiting out 10 s. The net is a safety net, not a measure. A check
//! that nothing more comes is made once [`Camera::stop`] has returned, which promises it.
//! The checks that wait for nothing take no net.

use crate::camera::{
    Auto, BinningMode, Camera, CameraCapabilities, CameraConfig, CameraEvent, Feature, FeatureKind,
    FrameSink, ModeFormat, Stepped, Trigger, describe,
};
use serde_json::json;
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tetera_core::frame::{Binning, PixelFormat};
use tetera_core::{Cancel, ErrorKind, Frame, Rect, Result};

/// Every check, each on a fresh camera from `make`, each failing past `net`.
pub fn all(make: &dyn Fn() -> Box<dyn Camera>, net: Duration) {
    capabilities_are_sound(&*make());
    configurations_round_trip(&*make(), net);
    bad_configurations_are_refused(&*make());
    a_snap_is_the_configured_frame(&*make(), net);
    a_snap_keeps_its_timeout_and_its_cancel(&*make(), net);
    a_stream_runs_in_order_and_stops_dead(&*make(), net);
    stopping_a_camera_not_streaming_does_nothing(&*make());
    a_software_trigger_gives_one_frame_each(&*make(), net);
    automatic_settings_settle_once(&*make(), net);
    vendor_features_keep_to_their_schemas(&*make(), net);
}

/// A sink that sends each frame down a channel.
pub fn channel_sink() -> (Arc<dyn FrameSink>, Receiver<Frame>) {
    let (tx, rx) = channel();
    let sink: Arc<dyn FrameSink> = Arc::new(move |frame: Frame| {
        let _ = tx.send(frame);
    });
    (sink, rx)
}

/// The kind of the error `result` must be.
fn kind<T: Debug>(result: Result<T>, what: &str) -> ErrorKind {
    match result {
        Ok(value) => panic!("{what}: an error was due, not {value:?}"),
        Err(e) => e.kind(),
    }
}

/// `ms` milliseconds.
fn ms(ms: f64) -> Duration {
    Duration::from_secs_f64(ms / 1e3)
}

/// That `range` runs up, between finite ends, in steps of more than nothing.
fn sound(range: &Stepped, what: &str) {
    let (min, max) = (range.span.min, range.span.max);
    assert!(
        min.is_finite() && max.is_finite() && min <= max,
        "{what}: a range runs up: {range:?}"
    );
    assert!(
        range.step.is_none_or(|s| s > 0.0 && s.is_finite()),
        "{what}: a step is more than nothing: {range:?}"
    );
}

/// The format of `config`'s mode: a panic if the camera hasn't it.
fn format_of<'a>(caps: &'a CameraCapabilities, config: &CameraConfig) -> &'a ModeFormat {
    (caps.mode_format(config))
        .unwrap_or_else(|| panic!("mode {} gives {:?}", config.mode, config.format))
}

/// It has modes that give frames, sound ranges, a default configuration it takes, and a
/// configuration now that it takes; it says how it bins if it bins; and its capabilities
/// and configuration survive JSON.
pub fn capabilities_are_sound(camera: &dyn Camera) {
    let caps = camera.capabilities();
    assert!(!caps.modes.is_empty(), "a camera has a mode");
    for (i, mode) in caps.modes.iter().enumerate() {
        let m = mode.id;
        assert!(
            caps.modes[..i].iter().all(|other| other.id != m),
            "mode {m}: each mode has a number of its own"
        );
        assert!(mode.width > 0 && mode.height > 0, "mode {m} has pixels");
        assert!(!mode.formats.is_empty(), "mode {m} gives a format");
        for f in &mode.formats {
            assert!(
                f.max_fps.is_finite() && f.max_fps > 0.0,
                "mode {m}'s rate is a number of frames a second, not {}",
                f.max_fps
            );
            let exposures = format!("mode {m}'s exposures in {}", describe(f.format));
            sound(&f.exposure_ms, &exposures);
        }
    }
    let ranges = [
        ("the gain", caps.gain),
        ("the frame rate", caps.frame_rate),
        (
            "the white balance",
            caps.white_balance.as_ref().map(|w| w.ratio),
        ),
    ];
    for (what, range) in ranges {
        if let Some(range) = range {
            sound(&range, what);
        }
    }
    assert_eq!(
        caps.binnings.is_empty(),
        caps.binning_modes.is_empty(),
        "a camera that bins says how, and one that doesn't says nothing: {:?} by {:?}",
        caps.binnings,
        caps.binning_modes
    );
    let config = caps.default_config();
    caps.check(&config)
        .expect("the default configuration is one it takes");
    caps.layout(&config)
        .expect("the default configuration lays out a frame");
    caps.check(&camera.config())
        .expect("its configuration now is one it takes");
    let json = serde_json::to_string(&caps).expect("capabilities are JSON");
    let back: CameraCapabilities = serde_json::from_str(&json).expect("and back");
    assert_eq!(back, caps, "capabilities survive JSON");
    let json = serde_json::to_string(&camera.config()).expect("a configuration is JSON");
    let back: CameraConfig = serde_json::from_str(&json).expect("and back");
    assert_eq!(back, camera.config(), "a configuration survives JSON");
}

/// An exposure `f` takes, near 10 ms, and between two of its steps if it has steps, so that
/// it must be rounded.
fn between_steps(f: &ModeFormat) -> Option<Duration> {
    let range = f.exposure_ms;
    let near = range.span.min.max(10.0).min(range.span.max);
    let between = near + range.step.unwrap_or(0.0) * 0.4;
    ([between, near].into_iter())
        .filter_map(|v| Duration::try_from_secs_f64(v / 1e3).ok())
        .find(|&e| f.takes_exposure(e))
}

/// Every mode in every format configures, reads back as [`CameraCapabilities::rounded`]
/// gives it, its exposure on that mode and format's own steps, and says so.
pub fn configurations_round_trip(camera: &dyn Camera, net: Duration) {
    let caps = camera.capabilities();
    let events = camera.subscribe();
    let base = caps.default_config();
    for mode in &caps.modes {
        for f in &mode.formats {
            let format = describe(f.format);
            let config = CameraConfig {
                mode: mode.id,
                format: f.format,
                exposure: (between_steps(f))
                    .unwrap_or_else(|| panic!("mode {} in {format} takes an exposure", mode.id)),
                ..base.clone()
            };
            let want = caps.rounded(&config);
            camera.configure(&config).expect("a configuration it takes");
            assert_eq!(
                camera.config(),
                want,
                "mode {} in {format} reads back as the HAL rounds it",
                mode.id
            );
            assert_eq!(
                events.recv_timeout(net).expect("an event"),
                CameraEvent::Configured { config: want },
                "configuring says so"
            );
        }
    }
}

/// A configuration it doesn't take is refused as an invalid argument, whatever is wrong
/// with it, and changes nothing.
pub fn bad_configurations_are_refused(camera: &dyn Camera) {
    let caps = camera.capabilities();
    let before = camera.config();
    let base = caps.default_config();
    let ids: Vec<u32> = caps.modes.iter().map(|m| m.id).collect();
    let mode = caps.mode(base.mode).expect("the default mode");
    let most = format_of(&caps, &base).exposure_ms.span.max;
    let mut bad = vec![
        CameraConfig {
            mode: (0..).find(|m| !ids.contains(m)).expect("a free number"),
            ..base.clone()
        },
        CameraConfig {
            format: PixelFormat::PlanarF32 { planes: 1 },
            ..base.clone()
        },
        CameraConfig {
            roi: Some(Rect::new(mode.width, 0, 16, 16)),
            ..base.clone()
        },
        CameraConfig {
            exposure: ms(most * 2.0 + 1_000.0),
            ..base.clone()
        },
        CameraConfig {
            white_balance: match base.white_balance {
                Some(_) => None,
                None => Some(crate::camera::WhiteBalance::NEUTRAL),
            },
            ..base.clone()
        },
    ];
    let gains = match caps.gain {
        Some(range) => vec![Some(range.span.min - 1.0), Some(f64::NAN), None],
        None => vec![Some(1.0)],
    };
    for gain in gains {
        bad.push(CameraConfig {
            gain,
            ..base.clone()
        });
    }
    let unbinned = (2..=4).map(|n| Binning { x: n, y: n });
    if let Some(binning) = unbinned.into_iter().find(|b| !caps.binnings.contains(b)) {
        bad.push(CameraConfig {
            binning,
            ..base.clone()
        });
    }
    let unmade = [BinningMode::Sum, BinningMode::Average]
        .into_iter()
        .find(|m| !caps.binning_modes.contains(m));
    if let (Some(&binning), Some(binning_mode)) = (caps.binnings.first(), unmade) {
        bad.push(CameraConfig {
            binning,
            binning_mode,
            ..base.clone()
        });
    }
    if !caps.triggers.contains(&Trigger::Software) {
        bad.push(CameraConfig {
            trigger: Trigger::Software,
            ..base.clone()
        });
    }
    for config in bad {
        assert!(caps.check(&config).is_err(), "the check refuses {config:?}");
        assert_eq!(
            kind(camera.configure(&config), "a configuration it doesn't take"),
            ErrorKind::InvalidArgument,
            "refused as an invalid argument: {config:?}"
        );
        assert_eq!(
            camera.config(),
            before,
            "a refused configuration changes nothing"
        );
    }
}

/// A snap is a frame of the configured layout, its metadata the configuration's and the
/// camera's, each numbered after the last.
pub fn a_snap_is_the_configured_frame(camera: &dyn Camera, net: Duration) {
    let caps = camera.capabilities();
    let mode = caps.modes.last().expect("a mode");
    let f = mode.formats.last().expect("a format");
    let span = f.exposure_ms.span;
    let config = caps.rounded(&CameraConfig {
        mode: mode.id,
        format: f.format,
        gain: caps.gain.map(|g| g.span.max),
        exposure: ms(span.min.max(1.0).min(span.max)),
        ..caps.default_config()
    });
    camera.configure(&config).expect("a configuration it takes");
    let a = camera.snap(net, &Cancel::new()).expect("a snap");
    let b = camera.snap(net, &Cancel::new()).expect("another");
    let layout = caps.layout(&config).expect("its layout");
    assert_eq!(*a.layout(), layout, "the configured layout");
    let meta = a.meta();
    let region = caps.sensor_region(&config).expect("its region");
    assert_eq!(
        (meta.gain, meta.exposure, meta.binning, meta.roi),
        (config.frame_gain(), config.exposure, config.binning, region),
        "the configured metadata"
    );
    assert!(meta.device.is_some(), "a camera's frames name it");
    assert_eq!(b.meta().device, meta.device, "the same camera");
    assert!(
        meta.exposure_end >= meta.exposure_start.mono,
        "an exposure ends after it starts"
    );
    assert!(b.meta().seq > meta.seq, "numbered in order");
    assert_eq!(
        a.data().len(),
        layout.bytes(),
        "the frame's bytes are all there"
    );
}

/// A snap that can't end within its timeout fails as a timeout, and a cancelled one as
/// cancelled.
pub fn a_snap_keeps_its_timeout_and_its_cancel(camera: &dyn Camera, net: Duration) {
    let caps = camera.capabilities();
    let base = caps.default_config();
    let range = format_of(&caps, &base).exposure_ms;
    let config = caps.rounded(&CameraConfig {
        exposure: ms(range.nearest(range.span.max.min(100.0))),
        ..base
    });
    camera.configure(&config).expect("a configuration it takes");
    let short = config.exposure / 4;
    assert_eq!(
        kind(
            camera.snap(short, &Cancel::new()),
            "a snap longer than its timeout"
        ),
        ErrorKind::Timeout,
        "a snap longer than its timeout"
    );
    let cancelled = Cancel::new();
    cancelled.cancel();
    assert_eq!(
        kind(camera.snap(net, &cancelled), "a cancelled snap"),
        ErrorKind::Cancelled,
        "a cancelled snap"
    );
}

/// Another configuration that changes the stream, if the camera has one.
fn another_stream(caps: &CameraCapabilities, config: &CameraConfig) -> Option<CameraConfig> {
    let mut others = (caps.modes.iter())
        .flat_map(|m| m.formats.iter().map(move |f| (m.id, f.format)))
        .map(|(mode, format)| CameraConfig {
            mode,
            format,
            ..config.clone()
        })
        .chain(caps.triggers.iter().map(|&trigger| CameraConfig {
            trigger,
            ..config.clone()
        }));
    others.find(|c| !c.same_stream(config) && caps.check(c).is_ok())
}

/// Streaming delivers frames in order; refuses meanwhile what would change its frames, and
/// takes what wouldn't, each frame after it labelled with the exposure before or after, as
/// [`Camera::configure`] says, until the new one reaches them; and once `stop` returns,
/// delivers nothing more and holds no sink.
pub fn a_stream_runs_in_order_and_stops_dead(camera: &dyn Camera, net: Duration) {
    let caps = camera.capabilities();
    let events = camera.subscribe();
    let (sink, frames) = channel_sink();
    camera.start(sink.clone()).expect("a stream starts");
    assert!(camera.is_streaming());
    let mut last: Option<Frame> = None;
    for _ in 0..5 {
        let frame = frames.recv_timeout(net).expect("a frame while streaming");
        if let Some(last) = last {
            let (a, b) = (last.meta(), frame.meta());
            assert!(
                b.seq > a.seq && b.exposure_start.mono >= a.exposure_start.mono,
                "in order: {} after {}",
                b.seq,
                a.seq
            );
        }
        last = Some(frame);
    }
    let config = camera.config();
    let busy = |result, what| assert_eq!(kind(result, what), ErrorKind::Busy, "{what}");
    busy(camera.start(sink.clone()), "a second start");
    busy(
        camera.snap(net, &Cancel::new()).map(drop),
        "a snap while streaming",
    );
    if let Some(other) = another_stream(&caps, &config) {
        busy(
            camera.configure(&other),
            "changing the frames while streaming",
        );
    }
    let range = format_of(&caps, &config).exposure_ms;
    let live = caps.rounded(&CameraConfig {
        exposure: ms(range.nearest(config.exposure.as_secs_f64() * 1e3 * 0.5)),
        ..config.clone()
    });
    if live.exposure != config.exposure {
        camera
            .configure(&live)
            .expect("an exposure set while streaming");
        let (before, after) = (config.exposure, live.exposure);
        let reached = (0..100)
            .map_while(|_| frames.recv_timeout(net).ok())
            .map(|f| f.meta().exposure)
            .inspect(|&e| {
                assert!(
                    e == before || e == after,
                    "each frame after an exposure set while streaming is labelled with the \
                     exposure before or after, {before:?} or {after:?}, not {e:?}"
                );
            })
            .any(|e| e == after);
        assert!(
            reached,
            "an exposure set while streaming reaches the frames"
        );
    }
    camera.stop().expect("the stream stops");
    assert!(!camera.is_streaming());
    frames.try_iter().for_each(drop);
    assert_eq!(
        Arc::strong_count(&sink),
        1,
        "once stop returns, the camera holds no clone of its sink"
    );
    let seen: Vec<CameraEvent> = events.try_iter().collect();
    assert_eq!(seen.first(), Some(&CameraEvent::Started), "{seen:?}");
    assert_eq!(seen.last(), Some(&CameraEvent::Stopped), "{seen:?}");
    let (sink, frames) = channel_sink();
    camera.start(sink).expect("a second stream");
    frames.recv_timeout(net).expect("a frame");
    camera.stop().expect("and it stops");
}

/// Stopping a camera that isn't streaming does nothing, and isn't an error.
pub fn stopping_a_camera_not_streaming_does_nothing(camera: &dyn Camera) {
    camera.stop().expect("nothing to stop");
    assert!(!camera.is_streaming());
    assert_eq!(
        kind(camera.trigger(), "a trigger without a stream"),
        ErrorKind::InvalidArgument,
        "a trigger without a stream"
    );
}

/// On a software trigger, each trigger gives one frame, and none comes untriggered: once
/// `stop` returns, as many came as were triggered. A trigger while free-running is refused.
pub fn a_software_trigger_gives_one_frame_each(camera: &dyn Camera, net: Duration) {
    let caps = camera.capabilities();
    if !caps.triggers.contains(&Trigger::Software) {
        return;
    }
    let triggered = CameraConfig {
        trigger: Trigger::Software,
        ..caps.default_config()
    };
    camera.configure(&triggered).expect("a software trigger");
    let (sink, frames) = channel_sink();
    camera.start(sink).expect("a stream");
    for _ in 0..3 {
        camera.trigger().expect("a trigger");
        frames.recv_timeout(net).expect("its frame");
    }
    camera.stop().expect("the stream stops");
    assert!(
        frames.try_recv().is_err(),
        "one frame for each trigger, and none untriggered"
    );
    camera
        .configure(&caps.default_config())
        .expect("free-running again");
    let (sink, _frames) = channel_sink();
    camera.start(sink).expect("a free-running stream");
    assert_eq!(
        kind(camera.trigger(), "a trigger while free-running"),
        ErrorKind::InvalidArgument,
        "a trigger while free-running"
    );
    camera.stop().expect("the stream stops");
}

/// `wait` returns at once with nothing under way. A run `Once` settles over frames: with
/// none it neither settles nor ignores its timeout or its cancel; while frames come it
/// settles, `Off` again, and says so.
pub fn automatic_settings_settle_once(camera: &dyn Camera, net: Duration) {
    let caps = camera.capabilities();
    let now = camera
        .wait(net, &Cancel::new())
        .expect("nothing to wait for");
    assert_eq!(
        now,
        camera.config(),
        "with nothing under way, the configuration now"
    );
    let once = |offered: &[Auto]| {
        if offered.contains(&Auto::Once) {
            Auto::Once
        } else {
            Auto::Off
        }
    };
    let balance = caps.white_balance.as_ref().map_or(&[][..], |w| &w.auto);
    let config = CameraConfig {
        exposure_auto: once(&caps.exposure_auto),
        white_balance_auto: once(balance),
        ..caps.default_config()
    };
    if config.exposure_auto == Auto::Off && config.white_balance_auto == Auto::Off {
        return;
    }
    camera.configure(&config).expect("a run Once");
    let events = camera.subscribe();
    assert_eq!(
        kind(
            camera.wait(Duration::ZERO, &Cancel::new()),
            "a run Once settles over frames, so a wait of no time without them"
        ),
        ErrorKind::Timeout,
        "a wait of no time, with no frames"
    );
    let cancelled = Cancel::new();
    cancelled.cancel();
    assert_eq!(
        kind(camera.wait(net, &cancelled), "a cancelled wait"),
        ErrorKind::Cancelled,
        "a cancelled wait"
    );
    camera.start(Arc::new(drop::<Frame>)).expect("a stream");
    let settled = (camera.wait(net, &Cancel::new())).expect("a run Once settles while frames come");
    assert_eq!(
        (settled.exposure_auto, settled.white_balance_auto),
        (Auto::Off, Auto::Off),
        "a run Once ends Off"
    );
    assert_eq!(
        settled,
        camera.config(),
        "wait gives the configuration it settled on"
    );
    caps.check(&settled)
        .expect("what it settled on is a configuration it takes");
    let said = (0..100)
        .map_while(|_| events.recv_timeout(net).ok())
        .any(|e| {
            e == CameraEvent::Settled {
                config: settled.clone(),
            }
        });
    assert!(said, "settling says so");
    camera.stop().expect("the stream stops");
}

/// Each vendor feature has a name of its own, a schema, and a value its schema takes. A
/// writable one takes its own value back and says so, leaving a configuration the
/// capabilities take, as [`Camera::capabilities`] says, and refuses a value of the wrong
/// type; a read-only one refuses any. An unknown name isn't found.
pub fn vendor_features_keep_to_their_schemas(camera: &dyn Camera, net: Duration) {
    let features = camera.features();
    let events = camera.subscribe();
    for (i, f) in features.iter().enumerate() {
        let name = &f.name;
        assert!(
            !name.is_empty() && features[..i].iter().all(|other| other.name != *name),
            "{name:?}: each feature has a name of its own"
        );
        assert!(
            f.schema()["title"].is_string(),
            "{name}: a schema, with a title"
        );
        let value = camera.feature(name).expect("its value reads");
        f.check(&value).expect("its value is one its schema takes");
        if !f.writable {
            assert_eq!(
                kind(camera.set_feature(name, &value), "a read-only feature set"),
                ErrorKind::InvalidArgument,
                "{name}: a read-only feature refuses a value"
            );
            continue;
        }
        camera
            .set_feature(name, &value)
            .expect("it takes its own value");
        assert_eq!(
            camera.feature(name).expect("it reads"),
            value,
            "{name} reads back"
        );
        assert_eq!(
            events.recv_timeout(net).expect("an event"),
            CameraEvent::FeatureSet {
                name: name.clone(),
                value: value.clone()
            },
            "{name}: setting a feature says so"
        );
        if let Err(e) = camera.capabilities().check(&camera.config()) {
            panic!("{name} set: the configuration is one the capabilities take now: {e}");
        }
        let wrong = match f.kind {
            FeatureKind::Bool => json!("yes"),
            _ => json!(true),
        };
        assert_eq!(
            kind(
                camera.set_feature(name, &wrong),
                "a value of the wrong type"
            ),
            ErrorKind::InvalidArgument,
            "{name}: a value of the wrong type is refused"
        );
        assert_eq!(
            camera.feature(name).expect("it reads"),
            value,
            "and changes nothing"
        );
    }
    let unknown = "NoSuchFeature-Tetera";
    assert!(Feature::find(&features, unknown).is_err());
    assert_eq!(
        kind(camera.feature(unknown), "an unknown feature"),
        ErrorKind::NotFound
    );
    assert_eq!(
        kind(
            camera.set_feature(unknown, &json!(1)),
            "an unknown feature set"
        ),
        ErrorKind::NotFound
    );
}

#[cfg(test)]
mod tests {
    //! The suite's own tests: a camera flawed on purpose, in one way for each check, fails
    //! it, within a short safety net.
    use super::*;

    use crate::contract::WAIT;
    use crate::fake::camera::FakeCamera;
    use serde_json::Value;
    use std::sync::Mutex;
    use tetera_core::frame::HostAllocator;
    use tetera_core::{FramePool, SystemClock};

    /// The safety net for a camera flawed on purpose: long enough for its frames, short
    /// enough that a check it fails by waiting fails soon.
    const NET: Duration = Duration::from_millis(500);

    /// A setting a flawed camera may ignore.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Setting {
        Mode,
        Format,
        Gain,
        Exposure,
    }

    /// What is wrong with a flawed camera.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        /// It has no modes.
        NoModes,
        /// Its first format's exposures run down.
        ExposuresRunDown,
        /// It bins, and doesn't say how.
        UnsaidBinning,
        /// It takes a configuration, and applies its default for one setting.
        Ignores(Setting),
        /// It reads back the configuration it was given, not rounded.
        ReadsBackUnrounded,
        /// It refuses a configuration it doesn't take as a hardware fault.
        RefusesAsAFault,
        /// Its snap waits past its timeout.
        SnapsPastItsTimeout,
        /// It streams, and delivers nothing.
        Silent,
        /// It keeps its sink after `stop`.
        KeepsItsSink,
        /// Stopping it when it isn't streaming is an error.
        FailsToStopWhenStill,
        /// Each triggered frame comes twice.
        TwoFramesATrigger,
        /// Its wait returns at once, settled or not.
        WaitsForNothing,
        /// It takes any value for a feature.
        TakesAnyValue,
        /// The first frame after an exposure set while it streams is labelled with one
        /// between the old and the new.
        LabelsBetween,
        /// Once a feature is set, what it can do no longer takes its configuration.
        UnfitOnceAFeatureIsSet,
    }

    /// The fake camera, with a flaw.
    struct Flawed {
        camera: FakeCamera,
        flaw: Flaw,
        given: Mutex<Option<CameraConfig>>,
        kept: Mutex<Vec<Arc<dyn FrameSink>>>,
        /// The exposure the next frame is labelled with, for [`Flaw::LabelsBetween`].
        between: Arc<Mutex<Option<Duration>>>,
        /// Whether a feature has been set, for [`Flaw::UnfitOnceAFeatureIsSet`].
        featured: Mutex<bool>,
    }

    fn flawed(flaw: Flaw) -> Flawed {
        Flawed {
            camera: FakeCamera::new(Arc::new(SystemClock::new()), 500.0),
            flaw,
            given: Mutex::new(None),
            kept: Mutex::new(Vec::new()),
            between: Arc::new(Mutex::new(None)),
            featured: Mutex::new(false),
        }
    }

    /// `frame`, labelled with the exposure `exposure`.
    fn relabelled(frame: &Frame, exposure: Duration) -> Frame {
        let pool = FramePool::new(*frame.layout(), 1, &HostAllocator).expect("a pool");
        let mut copy = pool.take().expect("a frame");
        copy.data_mut().copy_from_slice(frame.data());
        *copy.meta_mut() = frame.meta().clone();
        copy.meta_mut().exposure = exposure;
        copy.freeze()
    }

    impl Camera for Flawed {
        fn capabilities(&self) -> CameraCapabilities {
            let mut caps = self.camera.capabilities();
            match self.flaw {
                Flaw::NoModes => caps.modes.clear(),
                Flaw::UnsaidBinning => caps.binning_modes.clear(),
                Flaw::ExposuresRunDown => {
                    let range = &mut caps.modes[0].formats[0].exposure_ms.span;
                    (range.min, range.max) = (range.max, range.min);
                }
                Flaw::UnfitOnceAFeatureIsSet if *self.featured.lock().unwrap() => {
                    let past = self.camera.config().exposure.as_secs_f64() * 1e3 + 1.0;
                    for f in caps.modes.iter_mut().flat_map(|m| m.formats.iter_mut()) {
                        f.exposure_ms.span.min = past;
                        f.exposure_ms.span.max = f.exposure_ms.span.max.max(past);
                    }
                }
                _ => {}
            }
            caps
        }

        fn config(&self) -> CameraConfig {
            let given = self.given.lock().unwrap().clone();
            match (self.flaw, given) {
                (Flaw::ReadsBackUnrounded, Some(given)) => given,
                _ => self.camera.config(),
            }
        }

        fn configure(&self, config: &CameraConfig) -> Result<()> {
            let caps = self.camera.capabilities();
            match self.flaw {
                Flaw::Ignores(setting) => {
                    caps.check(config)?;
                    let default = caps.default_config();
                    let mut applied = config.clone();
                    match setting {
                        Setting::Mode => applied.mode = default.mode,
                        Setting::Format => applied.format = default.format,
                        Setting::Gain => applied.gain = default.gain,
                        Setting::Exposure => applied.exposure = default.exposure,
                    }
                    if caps.check(&applied).is_err() {
                        applied = default;
                    }
                    self.camera.configure(&applied)
                }
                Flaw::RefusesAsAFault => self.camera.configure(config).map_err(|e| {
                    if e.kind() == ErrorKind::InvalidArgument {
                        tetera_core::Error::hardware(e.to_string())
                    } else {
                        e
                    }
                }),
                Flaw::ReadsBackUnrounded => {
                    self.camera.configure(config)?;
                    *self.given.lock().unwrap() = Some(config.clone());
                    Ok(())
                }
                Flaw::LabelsBetween if self.camera.is_streaming() => {
                    let before = self.camera.config().exposure;
                    self.camera.configure(config)?;
                    let after = self.camera.config().exposure;
                    *self.between.lock().unwrap() = Some((before + after) / 2);
                    Ok(())
                }
                _ => self.camera.configure(config),
            }
        }

        fn start(&self, sink: Arc<dyn FrameSink>) -> Result<()> {
            match self.flaw {
                Flaw::KeepsItsSink => self.kept.lock().unwrap().push(sink.clone()),
                Flaw::Silent => return self.camera.start(Arc::new(drop::<Frame>)),
                Flaw::TwoFramesATrigger if self.config().trigger == Trigger::Software => {
                    let twice = move |frame: Frame| {
                        sink.deliver(frame.clone());
                        sink.deliver(frame);
                    };
                    return self.camera.start(Arc::new(twice));
                }
                Flaw::LabelsBetween => {
                    let between = self.between.clone();
                    let labelled = move |frame: Frame| match between.lock().unwrap().take() {
                        Some(exposure) => sink.deliver(relabelled(&frame, exposure)),
                        None => sink.deliver(frame),
                    };
                    return self.camera.start(Arc::new(labelled));
                }
                _ => {}
            }
            self.camera.start(sink)
        }

        fn stop(&self) -> Result<()> {
            if self.flaw == Flaw::FailsToStopWhenStill && !self.is_streaming() {
                return Err(tetera_core::Error::invalid_argument(
                    "the camera isn't streaming",
                ));
            }
            self.camera.stop()
        }

        fn is_streaming(&self) -> bool {
            self.camera.is_streaming()
        }

        fn snap(&self, timeout: Duration, cancel: &Cancel) -> Result<Frame> {
            if self.flaw == Flaw::SnapsPastItsTimeout {
                return self.camera.snap(WAIT, cancel);
            }
            self.camera.snap(timeout, cancel)
        }

        fn trigger(&self) -> Result<()> {
            self.camera.trigger()
        }

        fn wait(&self, timeout: Duration, cancel: &Cancel) -> Result<CameraConfig> {
            if self.flaw == Flaw::WaitsForNothing {
                return Ok(self.camera.config());
            }
            self.camera.wait(timeout, cancel)
        }

        fn features(&self) -> Vec<Feature> {
            self.camera.features()
        }

        fn feature(&self, name: &str) -> Result<Value> {
            self.camera.feature(name)
        }

        fn set_feature(&self, name: &str, value: &Value) -> Result<()> {
            if self.flaw == Flaw::TakesAnyValue {
                let features = self.camera.features();
                if Feature::find(&features, name)?.check(value).is_err() {
                    return Ok(());
                }
            }
            self.camera.set_feature(name, value)?;
            *self.featured.lock().unwrap() = true;
            Ok(())
        }

        fn subscribe(&self) -> Receiver<CameraEvent> {
            self.camera.subscribe()
        }
    }

    /// One of the suite's checks, given its net: those that wait for nothing drop it.
    type Check = fn(&dyn Camera, Duration);

    /// The message `check` panics with, on a camera with `flaw`, within [`NET`].
    fn failure(check: Check, flaw: Flaw) -> String {
        let camera = flawed(flaw);
        let checked = std::panic::AssertUnwindSafe(|| check(&camera, NET));
        let panic =
            std::panic::catch_unwind(checked).expect_err("the flawed camera fails the check");
        (panic.downcast_ref::<String>().cloned())
            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    }

    #[test]
    fn each_flaw_fails_its_check_saying_what_is_wrong() {
        let cases: [(Check, Flaw, &str); 18] = [
            (
                |c, _| capabilities_are_sound(c),
                Flaw::NoModes,
                "a camera has a mode",
            ),
            (
                |c, _| capabilities_are_sound(c),
                Flaw::ExposuresRunDown,
                "mode 0's exposures in Bayer16 RGGB, 12 bits: a range runs up",
            ),
            (
                |c, _| capabilities_are_sound(c),
                Flaw::UnsaidBinning,
                "a camera that bins says how",
            ),
            (
                configurations_round_trip,
                Flaw::Ignores(Setting::Mode),
                "mode 1 in Bayer16 RGGB, 12 bits reads back",
            ),
            (
                configurations_round_trip,
                Flaw::Ignores(Setting::Format),
                "mode 0 in Bayer8 RGGB reads back",
            ),
            (
                configurations_round_trip,
                Flaw::ReadsBackUnrounded,
                "reads back as the HAL rounds it",
            ),
            (
                a_snap_is_the_configured_frame,
                Flaw::Ignores(Setting::Gain),
                "the configured metadata",
            ),
            (
                a_snap_is_the_configured_frame,
                Flaw::Ignores(Setting::Exposure),
                "the configured metadata",
            ),
            (
                |c, _| bad_configurations_are_refused(c),
                Flaw::RefusesAsAFault,
                "refused as an invalid argument",
            ),
            (
                a_snap_keeps_its_timeout_and_its_cancel,
                Flaw::SnapsPastItsTimeout,
                "a snap longer than its timeout: an error was due",
            ),
            (
                a_stream_runs_in_order_and_stops_dead,
                Flaw::Silent,
                "a frame while streaming",
            ),
            (
                a_stream_runs_in_order_and_stops_dead,
                Flaw::KeepsItsSink,
                "the camera holds no clone of its sink",
            ),
            (
                |c, _| stopping_a_camera_not_streaming_does_nothing(c),
                Flaw::FailsToStopWhenStill,
                "nothing to stop",
            ),
            (
                a_software_trigger_gives_one_frame_each,
                Flaw::TwoFramesATrigger,
                "one frame for each trigger",
            ),
            (
                automatic_settings_settle_once,
                Flaw::WaitsForNothing,
                "a run Once settles over frames",
            ),
            (
                vendor_features_keep_to_their_schemas,
                Flaw::TakesAnyValue,
                "a value of the wrong type",
            ),
            (
                a_stream_runs_in_order_and_stops_dead,
                Flaw::LabelsBetween,
                "labelled with the exposure before or after",
            ),
            (
                vendor_features_keep_to_their_schemas,
                Flaw::UnfitOnceAFeatureIsSet,
                "the configuration is one the capabilities take now",
            ),
        ];
        for (check, flaw, said) in cases {
            let message = failure(check, flaw);
            assert!(message.contains(said), "{flaw:?}: {message:?}");
        }
    }

    #[test]
    #[should_panic(expected = "a value of the wrong type")]
    fn the_suite_runs_every_check_to_the_last() {
        all(&|| Box::new(flawed(Flaw::TakesAnyValue)), NET);
    }

    #[test]
    fn the_short_net_is_long_enough_for_a_sound_camera() {
        // So a flawed camera fails its check for its flaw, and not for the net.
        all(
            &|| Box::new(FakeCamera::new(Arc::new(SystemClock::new()), 500.0)),
            NET,
        );
    }
}
