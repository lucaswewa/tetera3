//! The provider `pylon` on `tetera-genicam`'s fake pylon, on a `ManualClock`, pylon never
//! loaded: the camera its settings name, or the first; none found, saying why where the
//! source can; one held once in this process; and what pylon's emulator can't show (R10),
//! a camera that leaves pylon's list as it's unplugged and comes back once it's plugged in.

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use tetera_ext_api::hal::CameraEvent;
use tetera_ext_api::hal::contract::WAIT;
use tetera_ext_api::prelude::*;
use tetera_ext_api::serde_json::{Value, json};
use tetera_genicam::fake::{FakeSdk, Fault, Shape};
use tetera_genicam::{GenicamCamera, GenicamSdk, Settings};
use tetera_pylon::{PylonSettings, PylonSource, Pylons};

/// A source of the one fake pylon, and why it finds no camera, if it says.
struct Fake {
    sdk: Arc<FakeSdk>,
    why_none: Option<String>,
}

impl PylonSource for Fake {
    fn sdk(&self, _: &PylonSettings, _: &Arc<dyn Clock>) -> Result<Arc<dyn GenicamSdk>> {
        Ok(self.sdk.clone())
    }

    fn why_none(&self) -> Option<String> {
        self.why_none.clone()
    }
}

/// The provider on a fake pylon, on a clock the test moves.
struct Rig {
    clock: Arc<ManualClock>,
    sdk: Arc<FakeSdk>,
    provider: Pylons,
}

fn rig(why_none: Option<&str>) -> Rig {
    let clock = Arc::new(ManualClock::default());
    let sdk = Arc::new(FakeSdk::new(clock.clone(), Shape::Pylon));
    let source = Fake {
        sdk: sdk.clone(),
        why_none: why_none.map(str::to_owned),
    };
    let provider = Pylons::with(source).expect("the provider");
    Rig {
        clock,
        sdk,
        provider,
    }
}

fn values(value: Value) -> Values {
    match value {
        Value::Object(values) => values,
        other => panic!("not an object: {other}"),
    }
}

impl Rig {
    /// The camera the settings `value` name, made.
    fn create(&self, value: Value) -> Result<Arc<dyn Camera>> {
        let clock: Arc<dyn Clock> = self.clock.clone();
        let devices = Devices::new();
        let setup = Setup {
            clock,
            settings: values(value),
            devices: &devices,
        };
        match self.provider.create(&setup)? {
            Device::Camera(camera) => Ok(camera),
            other => panic!("not a camera: {other:?}"),
        }
    }
}

/// The serial number of `camera`, a GenICam camera's.
fn serial(camera: &dyn Camera) -> String {
    let any = camera.as_any().expect("a camera that says what it is");
    let genicam = any
        .downcast_ref::<GenicamCamera>()
        .expect("a GenICam camera");
    genicam.info().serial.clone()
}

/// The first of `events` that `pick` takes, the others before it passed over.
fn until<T>(events: &Receiver<CameraEvent>, mut pick: impl FnMut(&CameraEvent) -> Option<T>) -> T {
    loop {
        let event = events.recv_timeout(WAIT).expect("an event");
        if let Some(found) = pick(&event) {
            return found;
        }
    }
}

#[test]
fn the_camera_its_serial_names_is_opened_or_else_the_first() {
    let rig = rig(None);
    let named = rig.sdk.serial().to_owned();
    let camera = rig
        .create(json!({"serial": named}))
        .expect("the camera named");
    assert_eq!(serial(&*camera), named);
    drop(camera);
    let first = rig.create(json!({})).expect("the first camera");
    assert_eq!(serial(&*first), named);
    drop(first);
    let unknown = rig
        .create(json!({"serial": "0815-9999"}))
        .err()
        .expect("none such");
    assert_eq!(unknown.kind(), ErrorKind::NotFound);
    let said = unknown.to_string();
    assert!(said.contains("finds no camera 0815-9999"), "{said}");
    assert!(said.contains(&named), "it says what it finds: {said}");
    let wrong = rig
        .create(json!({"serial": 815}))
        .err()
        .expect("not a serial");
    assert_eq!(wrong.kind(), ErrorKind::InvalidArgument);
}

#[test]
fn a_camera_found_nowhere_says_why_where_the_source_can() {
    let off = "pylon's simulated cameras are off: PYLON_CAMEMU isn't set";
    let rig = rig(Some(off));
    rig.sdk.fault(Fault::Unplug { said: false });
    let none = rig.create(json!({})).err().expect("no camera");
    assert_eq!(none.kind(), ErrorKind::NotFound);
    assert!(none.to_string().ends_with(off), "{none}");
    // A real camera's class can't be the emulator's: why the emulator is off isn't why.
    let usb = rig
        .create(json!({"device_class": "BaslerUsb"}))
        .err()
        .expect("none");
    assert!(!usb.to_string().contains("PYLON_CAMEMU"), "{usb}");
}

#[test]
fn a_camera_is_opened_once_in_this_process_and_again_once_let_go() {
    let rig = rig(None);
    let first = rig.create(json!({})).expect("the first opening");
    let second = rig.create(json!({})).err().expect("a second opening");
    assert_eq!(second.kind(), ErrorKind::Busy, "{second}");
    assert_eq!(rig.sdk.opens(), 1, "the SDK isn't asked for it twice");
    drop(first);
    assert!(!rig.sdk.is_open(), "it closes as it's dropped");
    let again = rig.create(json!({})).expect("opened again");
    assert_eq!(serial(&*again), rig.sdk.serial());
}

#[test]
fn a_camera_unplugged_leaves_pylons_list_and_comes_back_once_plugged_in() {
    let retry = Settings::default().retry_every;
    let rig = rig(None);
    let camera = rig.create(json!({})).expect("the camera");
    let events = camera.subscribe();
    let config = camera.config();
    // Unplugged, as pylon's removal callback says: the emulator's stays listed.
    rig.sdk.fault(Fault::Unplug { said: true });
    let (at, why) = until(&events, |e| match e {
        CameraEvent::Disconnected { at, message } => Some((at.mono, message.clone())),
        _ => None,
    });
    assert_eq!(at, rig.clock.now(), "at once, as pylon says it");
    assert!(why.contains("unplugged"), "{why}");
    assert_eq!(
        camera.configure(&config).err().map(|e| e.kind()),
        Some(ErrorKind::Hardware),
        "gone, it can't be set"
    );
    // Looked for every `retry_every`, and not found until it's plugged in again.
    assert!(rig.clock.wait_for_waiters(1, WAIT), "the keeper waits");
    let looks = rig.sdk.listings();
    rig.clock.advance(retry);
    assert!(
        rig.clock.wait_for_waiters(1, WAIT),
        "the keeper waits again"
    );
    assert_eq!(rig.sdk.listings(), looks + 1, "it looked, and found none");
    rig.sdk.fault(Fault::Replug);
    rig.clock.advance(retry * 2);
    until(&events, |e| {
        matches!(e, CameraEvent::Reconnected { .. }).then_some(())
    });
    assert_eq!(camera.config(), config, "set as it was");
}
