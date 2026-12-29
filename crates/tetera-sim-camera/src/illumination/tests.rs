//! The simulated light's own tests: what it keeps and checks, the HAL's contract, its
//! provider, and the simulated camera in it, made as the host makes them.

use super::*;
use crate::VirtualCamera;
use crate::provider::{SimCameraSettings, SimCameras};
use serde_json::{Value, json};
use tetera_ext_api::devices;
use tetera_hal::camera::Camera;
use tetera_hal::contract::{WAIT, illumination as contract};
use tetera_hal::fake::stage::{FakeStage, Pace};

/// The safety net: past it a test fails rather than hangs. Never a measure.
const NET: Duration = Duration::from_secs(60);

fn lit(level: f64, kelvin: Option<f64>) -> LightState {
    LightState {
        on: true,
        level,
        colour_temperature_k: kelvin,
    }
}

#[test]
fn it_starts_on_at_full_and_keeps_and_checks_what_it_is_set_to() {
    let lamp = VirtualIllumination::new().unwrap();
    let events = lamp.subscribe();
    assert_eq!(lamp.state(CHANNEL).unwrap(), AT_FULL, "on, at full");
    let caps = lamp.capabilities();
    assert_eq!(caps.channels.len(), 1);
    let c = &caps.channels[0];
    assert_eq!(
        (
            c.name.as_str(),
            c.dimmable,
            c.colour_temperature_k,
            c.flash_ms
        ),
        (CHANNEL, true, Some(KELVINS), None)
    );
    lamp.set(CHANNEL, lit(0.5, Some(5_000.0))).unwrap();
    assert_eq!(lamp.state(CHANNEL).unwrap(), lit(0.5, Some(5_000.0)));
    // A colour it doesn't give, and a channel it hasn't, are refused, and change nothing.
    let e = lamp.set(CHANNEL, lit(0.5, Some(9_000.0))).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    let e = lamp.set("uv", lit(1.0, None)).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(lamp.state(CHANNEL).unwrap(), lit(0.5, Some(5_000.0)));
    lamp.off(CHANNEL).unwrap();
    assert_eq!(
        lamp.state(CHANNEL).unwrap(),
        LightState {
            on: false,
            ..lit(0.5, Some(5_000.0))
        },
        "off keeps its level"
    );
    assert_eq!(
        events.try_iter().count(),
        2,
        "each setting said, no refusal"
    );
    let e = lamp
        .flash(CHANNEL, 1.0, Duration::from_millis(1))
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument, "it doesn't flash");
}

#[test]
fn it_keeps_the_illuminations_contract() {
    contract::all(&|| Box::new(VirtualIllumination::new().unwrap()), WAIT);
}

#[test]
fn its_provider_keeps_the_rules_for_devices_and_registers_beside_the_cameras() {
    let provider = SimLights::new().unwrap();
    devices::check(&provider).unwrap();
    let d = provider.descriptor();
    assert_eq!((d.kind.as_str(), d.role), (KIND, Role::Illumination));
    assert_eq!(d.settings.version, VERSION);
    assert!(d.settings.defaults.is_empty(), "it has no settings");
    let mut registrar = Registrar::new();
    let about = About::new(
        "tetera.sim-camera",
        "Simulated camera",
        Version::new(0, 1, 0),
    );
    (registrar.install(&extension::from_fn(about, crate::register))).unwrap();
    let role = |kind: &str| {
        registrar
            .devices()
            .get(kind)
            .map(|p| p.item.descriptor().role)
    };
    assert_eq!(
        (role(KIND), role(crate::KIND)),
        (Some(Role::Illumination), Some(Role::Camera))
    );
    // The host makes the light before the camera, which finds it among those made before.
    let at = |role: Role| Role::ORDER.iter().position(|r| *r == role);
    assert!(at(Role::Illumination) < at(Role::Camera));
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let none = Devices::new();
    let made = provider.create(&Setup::new(clock.clone(), Values::new(), &none));
    let Ok(Device::Illumination(light)) = made else {
        panic!("a light")
    };
    assert_eq!(light.state(CHANNEL).unwrap(), AT_FULL);
    assert!(
        (light.as_any())
            .and_then(|a| a.downcast_ref::<VirtualIllumination>())
            .is_some(),
        "the simulated light"
    );
    let mut unknown = Values::new();
    unknown.insert("level".into(), json!(0.5));
    let refused = provider.create(&Setup::new(clock, unknown, &none));
    assert_eq!(
        refused.err().map(|e| e.kind()),
        Some(ErrorKind::InvalidArgument)
    );
}

// The simulated camera in it.

/// The simulated camera's settings by default, as its provider's schema gives them.
fn defaults() -> Values {
    SimCameras::new()
        .unwrap()
        .settings()
        .schema()
        .defaults
        .clone()
}

/// `values` with `changes`, an object, over them.
fn with(values: &Values, changes: &Value) -> Values {
    let mut out = values.clone();
    for (name, value) in changes.as_object().expect("an object") {
        out.insert(name.clone(), value.clone());
    }
    out
}

/// The simulated camera, in the simulated light if `lit`, each made by its provider as the
/// host makes them: on a fake stage, the light before the camera, on a clock the test moves.
struct Instrument {
    clock: ManualClock,
    light: Option<Arc<dyn Illumination>>,
    camera: Arc<dyn Camera>,
}

impl Instrument {
    fn new(lit: bool, settings: &Values) -> Self {
        let clock = ManualClock::default();
        let shared: Arc<dyn Clock> = Arc::new(clock.clone());
        let stage = Arc::new(FakeStage::new(shared.clone(), Pace::Instant));
        let mut devices = Devices::new().with(Device::Stage(stage));
        let light = lit.then(|| {
            let setup = Setup::new(shared.clone(), Values::new(), &devices);
            let Ok(Device::Illumination(light)) = SimLights::new().unwrap().create(&setup) else {
                panic!("a light")
            };
            light
        });
        if let Some(light) = &light {
            devices = devices.with(Device::Illumination(light.clone()));
        }
        let setup = Setup::new(shared, settings.clone(), &devices);
        let Ok(Device::Camera(camera)) = SimCameras::new().unwrap().create(&setup) else {
            panic!("a camera")
        };
        Self {
            clock,
            light,
            camera,
        }
    }

    /// Sets its light's channel to `state`.
    fn set(&self, state: LightState) {
        let light = self.light.as_ref().expect("a light");
        light.set(CHANNEL, state).unwrap();
    }

    /// A snap, the clock stepped through its exposure and read-out.
    fn snap(&self) -> Frame {
        let sim = (self.camera.as_any())
            .and_then(|a| a.downcast_ref::<VirtualCamera>())
            .expect("the simulated camera");
        let span = sim.timing().expect("its timing").span();
        std::thread::scope(|s| {
            let shot = s.spawn(|| self.camera.snap(NET, &Cancel::new()));
            assert!(
                self.clock.wait_for_waiters(1, NET),
                "a snap waits on its clock"
            );
            self.clock.advance(span);
            shot.join().expect("the snap").expect("a frame")
        })
    }
}

/// A frame's pixels, row by row, without the padding its rows may have.
fn pixels(frame: &Frame) -> Vec<u8> {
    let l = frame.layout();
    let row = l.width as usize * l.format.bytes_per_pixel();
    (frame.data().chunks(l.stride).take(l.height as usize))
        .flat_map(|r| &r[..row])
        .copied()
        .collect()
}

/// How many of two frames' bytes differ: none if they are the same to the bit, of the same
/// layout.
fn differ(a: &Frame, b: &Frame) -> usize {
    assert_eq!(a.layout(), b.layout());
    let (a, b) = (pixels(a), pixels(b));
    a.iter().zip(&b).filter(|(a, b)| a != b).count()
}

/// A frame's mean count.
fn mean(frame: &Frame) -> f64 {
    let l = frame.layout();
    let bytes = pixels(frame);
    let sum: f64 = if l.format.bytes_per_sample() == 2 {
        (bytes.as_chunks::<2>().0)
            .iter()
            .map(|b| f64::from(u16::from_le_bytes(*b)))
            .sum()
    } else {
        bytes.iter().map(|b| f64::from(*b)).sum()
    };
    sum / f64::from(l.width * l.height)
}

#[test]
fn in_the_light_at_full_the_camera_draws_what_it_draws_without_one_to_the_bit() {
    // On the defaults, then with the conditions a calibration finds: a fixed pattern,
    // vignetting and an uneven light among them.
    let conditions = json!({
        "fixed_offset_e": 3.0,
        "fixed_response": 0.01,
        "hot_fraction": 2e-4,
        "light_unevenness": 0.1,
        "optics_dust": 5,
        "mount_rotation_deg": 0.6,
    });
    for settings in [defaults(), with(&defaults(), &conditions)] {
        let (lit, unlit) = (
            Instrument::new(true, &settings),
            Instrument::new(false, &settings),
        );
        for n in 0..2 {
            let (a, b) = (lit.snap(), unlit.snap());
            assert_eq!(differ(&a, &b), 0, "frame {n}'s bytes");
        }
    }
}

#[test]
fn off_dimmed_or_coloured_it_is_as_the_cameras_own_light_would_be_from_the_next_frame() {
    // The sensor's fixed pattern on, so that the dark frames carry it.
    let pattern = json!({"fixed_offset_e": 3.0, "fixed_response": 0.01, "hot_fraction": 2e-4});
    let settings = with(&defaults(), &pattern);
    let own = SimCameraSettings::default();
    // Off: the sensor's dark signal alone, as a camera's whose own light gives none.
    let lamp = Instrument::new(true, &settings);
    let dark = Instrument::new(false, &with(&settings, &json!({"light_intensity": 0.0})));
    let (first, unlit) = (lamp.snap(), dark.snap());
    assert!(mean(&first) > mean(&unlit) + 100.0, "lit, to begin with");
    lamp.set(LightState {
        on: false,
        ..AT_FULL
    });
    assert_eq!(
        differ(&lamp.snap(), &dark.snap()),
        0,
        "off, from the next frame"
    );
    lamp.set(AT_FULL);
    let again = lamp.snap();
    assert!((mean(&again) - mean(&first)).abs() < 1.0, "on again");
    // Half its level, as its own light at half; a colour set, as its own light of that colour.
    let half = with(
        &settings,
        &json!({"light_intensity": own.light_intensity * 0.5}),
    );
    let warm = with(&settings, &json!({"colour_temperature_k": 5_000.0}));
    for (state, its_own) in [(lit(0.5, None), half), (lit(1.0, Some(5_000.0)), warm)] {
        let lamp = Instrument::new(true, &settings);
        let like = Instrument::new(false, &its_own);
        lamp.set(state);
        assert_eq!(differ(&lamp.snap(), &like.snap()), 0, "{state:?}");
    }
}
