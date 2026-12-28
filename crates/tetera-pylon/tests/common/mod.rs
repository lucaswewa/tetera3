//! What the gated tests share: whether they run, with `TETERA_PYLON=1`, and pylon started
//! with its emulator's cameras alone.
//!
//! The gates don't set `TETERA_PYLON`. Each gated test is the one test of its file, so that
//! it runs alone in its process, as the emulator is shared by nothing; run them one at a
//! time, by hand, with `PYLON_CAMEMU` set (plan §7.4):
//!
//! ```powershell
//! $env:TETERA_PYLON = '1'; $env:PYLON_CAMEMU = '2'
//! cargo test -p tetera-pylon --test emulator_suite
//! cargo test -p tetera-pylon --test emulator_faults
//! cargo test -p tetera-pylon --test emulator_kept
//! cargo build -p tetera-server; cargo test -p tetera-pylon --test server
//! ```

#![allow(dead_code)]

use tetera_genicam::GenicamSdk;
use tetera_pylon::{EMULATOR_CLASS, Pylon, PylonSdk};

/// The variable that turns the gated tests on (CLAUDE.md, "Tests").
pub const GATE: &str = "TETERA_PYLON";

/// Whether the gated tests run: `TETERA_PYLON=1`.
pub fn on() -> bool {
    let value = std::env::var(GATE).unwrap_or_default();
    ["1", "true", "yes", "on"]
        .iter()
        .any(|on| value.trim().eq_ignore_ascii_case(on))
}

/// Says a gated test is skipped, if it is: `true` if it runs.
pub fn runs() -> bool {
    if !on() {
        eprintln!("skipped: set {GATE}=1, and PYLON_CAMEMU=2, to run pylon's emulator's tests");
    }
    on()
}

/// pylon started, keeping to its emulator's cameras, or `None`, said, if the gated tests
/// don't run. With them on, pylon and its emulator must be there: the test fails, saying
/// how to get them, if not. A real camera pylon lists is left closed, and said.
pub fn emulator() -> Option<PylonSdk> {
    if !runs() {
        return None;
    }
    let pylon = Pylon::load().unwrap_or_else(|e| panic!("{GATE}=1 promises pylon: {e}"));
    let count =
        (pylon.emulator()).unwrap_or_else(|e| panic!("{GATE}=1 promises its emulator: {e}"));
    let sdk = PylonSdk::with(pylon).expect("pylon starts");
    let listed = sdk.cameras().expect("pylon lists its cameras");
    for real in listed.iter().filter(|c| c.transport != EMULATOR_CLASS) {
        eprintln!(
            "pylon lists a camera that isn't its emulator's, left closed: {} {}, of the class {}",
            real.serial,
            real.maker_and_model(),
            real.transport
        );
    }
    let sdk = sdk.only(EMULATOR_CLASS);
    let cameras = sdk.cameras().expect("pylon lists its emulator's cameras");
    assert_eq!(
        cameras.len(),
        count as usize,
        "as many emulated cameras as PYLON_CAMEMU says: {cameras:?}"
    );
    assert!(cameras.iter().all(|c| c.transport == EMULATOR_CLASS));
    Some(sdk)
}
