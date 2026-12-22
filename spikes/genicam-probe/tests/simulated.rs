//! Runs on the simulated cameras, each only with its variable set: `TETERA_PYLON=1` for
//! pylon's emulator, which also needs `PYLON_CAMEMU`, and `TETERA_VIMBA=1` for Vimba X's
//! Camera Simulator. Without them each test passes having done nothing.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use genicam_probe::pylon::Pylon;
use genicam_probe::vimba::VimbaX;
use genicam_probe::{Camera, Grabbed, Kind};

fn wanted(variable: &str) -> bool {
    let set = std::env::var(variable).is_ok_and(|value| value == "1");
    if !set {
        eprintln!("skipped: {variable} isn't 1");
    }
    set
}

/// Whether `done` held within `most`, polled every 10 ms.
fn until(most: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Frames counted as they come: whole ones of the expected size, others.
#[derive(Default)]
struct Count {
    whole: u64,
    misshapen: u64,
    incomplete: u64,
}

fn counting(width: u32, height: u32) -> (Arc<Mutex<Count>>, genicam_probe::Deliver) {
    let count = Arc::new(Mutex::new(Count::default()));
    let deliver = {
        let count = Arc::clone(&count);
        move |frame: Grabbed<'_>| {
            let mut count = count.lock().unwrap_or_else(|e| e.into_inner());
            match (
                frame.complete,
                (frame.width, frame.height) == (width, height),
            ) {
                (false, _) => count.incomplete += 1,
                (true, true) => count.whole += 1,
                (true, false) => count.misshapen += 1,
            }
        }
    };
    (count, Box::new(deliver))
}

fn number(camera: &dyn Camera, name: &str) -> f64 {
    let value = camera.get(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    value
        .parse()
        .unwrap_or_else(|_| panic!("{name} reads {value}"))
}

/// What both simulators must do: name the camera, describe its size and formats, take an
/// exposure, and grab whole frames of the size set, in a mono format.
fn exercise(camera: &dyn Camera) {
    let info = camera.info();
    assert!(
        !info.serial.is_empty() && !info.model.is_empty(),
        "{info:?}"
    );
    let format = camera
        .feature("PixelFormat")
        .expect("read")
        .expect("PixelFormat");
    let Kind::Enumeration { choices } = format.kind else {
        panic!("PixelFormat is {:?}", format.kind)
    };
    assert!(choices.iter().any(|c| c == "Mono8"), "{choices:?}");
    camera.set("PixelFormat", "Mono8").expect("Mono8");
    let exposure = match camera.feature("ExposureTime").expect("read") {
        Some(_) => "ExposureTime",
        None => "ExposureTimeAbs",
    };
    camera.set(exposure, "20000").expect("an exposure of 20 ms");
    assert_eq!(number(camera, exposure), 20000.0);
    let (width, height) = (
        number(camera, "Width") as u32,
        number(camera, "Height") as u32,
    );
    let (count, deliver) = counting(width, height);
    let grabbing = camera.grab(4, deliver).expect("grab");
    let five = until(Duration::from_secs(10), || {
        count.lock().expect("count").whole >= 5
    });
    grabbing.stop().expect("stop");
    assert!(five, "five whole frames within 10 s");
    assert_eq!(count.lock().expect("count").misshapen, 0);
}

#[test]
fn pylons_emulator_grabs_and_fails_frames_when_asked() {
    if !wanted("TETERA_PYLON") {
        return;
    }
    let pylon = Pylon::load().unwrap_or_else(|e| panic!("{e}"));
    pylon.emulator().unwrap_or_else(|e| panic!("{e}"));
    // An emulated camera, never a real one.
    let serial = (pylon
        .cameras()
        .unwrap_or_else(|e| panic!("{e}"))
        .into_iter())
    .find(|info| info.transport == genicam_probe::pylon::EMULATOR_CLASS)
    .map(|info| info.serial)
    .expect("an emulated camera");
    let camera = pylon.open(Some(&serial)).unwrap_or_else(|e| panic!("{e}"));
    exercise(&camera);
    // The emulator fails frames on request: the grab must say they are incomplete.
    let (width, height) = (
        number(&camera, "Width") as u32,
        number(&camera, "Height") as u32,
    );
    let (count, deliver) = counting(width, height);
    let grabbing = camera.grab(4, deliver).expect("grab");
    assert!(until(Duration::from_secs(10), || count
        .lock()
        .expect("count")
        .whole
        >= 2));
    camera
        .set("ForceFailedBufferCount", "2")
        .expect("a count of 2");
    camera.execute("ForceFailedBuffer").expect("fail two");
    let failed = until(Duration::from_secs(10), || {
        count.lock().expect("count").incomplete >= 2
    });
    grabbing.stop().expect("stop");
    assert!(failed, "two incomplete frames within 10 s");
}

#[test]
fn vimbas_simulator_grabs() {
    if !wanted("TETERA_VIMBA") {
        return;
    }
    let vimba = VimbaX::load().unwrap_or_else(|e| panic!("{e}"));
    let session = vimba.start(None).unwrap_or_else(|e| panic!("{e}"));
    session.simulator().unwrap_or_else(|e| panic!("{e}"));
    let camera = session.open(None).unwrap_or_else(|e| panic!("{e}"));
    exercise(&camera);
}
