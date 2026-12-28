//! A second process opening the camera this one holds, which P2.05 could check only on its
//! fake (P2.26): VmbC refuses it, the driver and the core say `Busy`, and this process's
//! stream goes on, frame after frame. The test runs itself again as that second process.
//! With `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it, as `camera.rs` is.

mod common;

use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::channel;
use tetera_core::{Clock, Frame, SystemClock};
use tetera_genicam::{GenicamCamera, GenicamSdk, Lost};
use tetera_hal::{Camera, CameraEvent};
use tetera_vimba::{Vimba, VimbaX};

/// Set in the second process, which tries the camera and says what it found.
const SECOND: &str = "TETERA_VIMBA_SECOND_PROCESS";

/// This test's name, which the second process runs alone.
const NAME: &str = "a_second_process_is_refused_the_camera_this_one_holds";

#[test]
fn a_second_process_is_refused_the_camera_this_one_holds() {
    let Some(id) = common::camera("a camera another process holds") else {
        return;
    };
    if std::env::var_os(SECOND).is_some() {
        second(&id);
        return;
    }
    let (session, info) = common::start_for(&id);
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = GenicamCamera::open(sdk, Some(&info.id), clock);
    let camera = camera.unwrap_or_else(|e| panic!("{id} opens: {e}"));
    let events = camera.subscribe();
    let (send, frames) = channel();
    let sink = move |frame: Frame| {
        let _ = send.send(frame.meta().seq);
    };
    camera.start(Arc::new(sink)).expect("it streams");
    let next = || (frames.recv_timeout(common::CAMERA_NET)).expect("a frame comes");
    let mut seqs = vec![next()];

    let me = std::env::current_exe().expect("this test's path");
    let ran = Command::new(me)
        .args([NAME, "--exact", "--nocapture", "--test-threads=1"])
        .env(SECOND, "1")
        .env(common::CAMERA, &info.id)
        .output()
        .expect("the second process runs");
    let out = String::from_utf8_lossy(&ran.stdout);
    // Each answer is on a line of its own, but the first follows libtest's own name for the
    // test on its line.
    let said: Vec<&str> = (out.lines())
        .filter_map(|l| l.split_once("second: ").map(|(_, said)| said))
        .collect();
    let whole = format!("{out}{}", String::from_utf8_lossy(&ran.stderr));
    assert!(ran.status.success(), "the second process failed: {whole}");
    eprintln!("the second process found: {said:#?}");

    seqs.extend(frames.try_iter());
    for _ in 0..5 {
        seqs.push(next());
    }
    camera.stop().expect("it stops");
    let said_of = |what: &str| {
        let line = said.iter().find(|l| l.starts_with(what));
        line.unwrap_or_else(|| panic!("the second process said nothing of {what}: {whole}"))
    };
    assert!(said_of("listed").starts_with("listed: yes"), "{said:#?}");
    assert!(said_of("driver").starts_with("driver: Busy"), "{said:#?}");
    assert!(said_of("core").starts_with("core: Busy"), "{said:#?}");
    for pair in seqs.windows(2) {
        assert_eq!(
            pair[1],
            pair[0] + 1,
            "this process's stream went on: {seqs:?}"
        );
    }
    let events: Vec<CameraEvent> = events.try_iter().collect();
    assert!(
        !(events.iter()).any(|e| matches!(
            e,
            CameraEvent::Dropped { .. } | CameraEvent::Disconnected { .. }
        )),
        "{events:#?}"
    );
    eprintln!(
        "this process's stream went on, {} frames while the second tried",
        seqs.len()
    );
}

/// The second process: lists the cameras and tries the one named, through the driver and
/// through the core, saying what each gave on its own line.
fn second(id: &str) {
    let vimba = VimbaX::load().unwrap_or_else(|e| panic!("Vimba X: {e}"));
    let session = (vimba.start(None)).unwrap_or_else(|e| panic!("Vimba X starts: {e}"));
    let cameras = session.cameras().expect("its cameras");
    let Some(info) = cameras.iter().find(|c| c.id == id).cloned() else {
        println!("second: listed: no, among {cameras:?}");
        return;
    };
    println!("second: listed: yes, {info:?}");
    let sdk: Arc<dyn GenicamSdk> = Arc::new(Vimba::new(session));
    match sdk.open(&info, Lost::new(|_| {})) {
        Ok(_) => println!("second: driver: opened"),
        Err(e) => println!("second: driver: {:?}: {e}", e.kind()),
    }
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    match GenicamCamera::open(sdk, Some(id), clock) {
        Ok(_) => println!("second: core: opened"),
        Err(e) => println!("second: core: {:?}: {e}", e.kind()),
    }
}
