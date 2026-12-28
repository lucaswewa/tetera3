//! The sessions recorded on grblHAL's simulator and kept with the crate's tests, one for each
//! check of the HAL's stage suite, in the suite's order: `tests/simulator.rs` records them
//! with `TETERA_GRBL_SIM=1` and `TETERA_GRBL_RECORD=1`, and `tests/recorded.rs` plays the
//! suite back on them without the simulator (P2.07).

use std::path::{Path, PathBuf};

/// The variable that has the simulator's tests record the sessions again, with
/// `TETERA_GRBL_SIM=1`.
pub const RECORD: &str = "TETERA_GRBL_RECORD";

/// The suite's checks, in the order `contract::stage::all` runs them, each session named
/// after its own.
pub const CHECKS: [&str; 11] = [
    "capabilities_are_sound",
    "a_move_ends_where_it_was_sent",
    "a_move_by_is_relative",
    "targets_beyond_the_travel_are_refused",
    "a_halt_stills_a_move",
    "a_jog_runs_until_stopped",
    "a_cancel_ends_a_wait",
    "homing_takes_it_home",
    "a_halted_homing_is_left_in_alarm",
    "backlash_is_kept_and_its_moves_end_on_target",
    "halting_a_still_stage_does_nothing",
];

/// Where they are kept.
pub fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("simulator")
}

/// The session for the suite's check `i`, from 0.
pub fn path(i: usize) -> PathBuf {
    let name = CHECKS[i].replace('_', "-");
    folder().join(format!("{:02}-{name}.session", i + 1))
}

/// The lines its header has after the recorder's own, for the suite's check `i`.
pub fn header(i: usize) -> Vec<String> {
    vec![
        format!(
            "check {} of the HAL's stage suite, {}, on grblHAL's simulator as built, at its \
             own pace, in a fresh folder: the stage on its defaults, by TCP, on the system's clock",
            i + 1,
            CHECKS[i]
        ),
        format!(
            "recorded by tests/simulator.rs with TETERA_GRBL_SIM=1 and {RECORD}=1; the suite \
             is played back on it by tests/recorded.rs"
        ),
    ]
}
