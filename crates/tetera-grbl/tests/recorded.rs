//! The HAL's stage suite played back on the sessions recorded on grblHAL's simulator, without
//! it, so that the gates check the driver against grblHAL's own text (P2.07): each check on
//! a stage of its own, on its own session played back leniently, on a manual clock, and so
//! is the check a stage that doesn't home runs out of alarm (P2.28). Every line and
//! real-time byte the stage writes must be what the stage on the simulator sent, but its
//! `?`s, which come at its own pace; and the sessions kept are clean of grblHAL's words.
//!
//! To record them again, run `tests/simulator.rs` with `TETERA_GRBL_SIM=1` and
//! `TETERA_GRBL_RECORD=1`.

mod common;

use common::rig::Rig;
use common::sessions::{self, CHECKS, KEPT, RECORD, UNLOCKED};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use tetera_grbl::record::{CLEANED, clean_session};
use tetera_grbl::{Player, Session};
use tetera_hal::contract::{self, WAIT};
use tetera_hal::stage::{Stage, StageState};

/// Session `i`, read: the suite's check's, or the unlock's.
fn session(i: usize) -> Session {
    let path = sessions::path(i);
    Session::read(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: record the sessions again, with TETERA_GRBL_SIM=1 and {RECORD}=1",
            path.display()
        )
    })
}

/// How a play went: how far, and what the stage sent that the session's didn't.
fn play(i: usize, player: &Player) -> String {
    let (played, of) = player.played();
    format!(
        "{}: {played} entries played of {of}, {} sends to come, mismatch {:?}",
        sessions::check(i),
        player.sends_left(),
        player.mismatch()
    )
}

#[test]
fn the_hals_stage_suite_passes_on_the_sessions_recorded_on_the_simulator() {
    let players: Mutex<Vec<Arc<Player>>> = Mutex::new(Vec::new());
    let make = || -> Box<dyn Stage> {
        let mut players = players.lock().unwrap_or_else(PoisonError::into_inner);
        let i = players.len();
        assert!(
            i < CHECKS.len(),
            "the suite has a check with no session: name it in CHECKS and record again"
        );
        let rig = Rig::played(&session(i));
        players.push(rig.player());
        Box::new(rig)
    };
    let ran = catch_unwind(AssertUnwindSafe(|| contract::stage::all(&make, WAIT)));
    let players = players.into_inner().unwrap_or_else(PoisonError::into_inner);
    let plays: Vec<String> = players
        .iter()
        .enumerate()
        .map(|(i, p)| play(i, p))
        .collect();
    if let Err(failed) = ran {
        eprintln!("the plays, to the check that failed:\n{}", plays.join("\n"));
        resume_unwind(failed);
    }
    assert_eq!(
        players.len(),
        CHECKS.len(),
        "a check with a session didn't run"
    );
    for (player, play) in players.iter().zip(&plays) {
        // Its last `?`s aside, the stage sent all the session's stage did, and only that.
        assert!(
            player.mismatch().is_none() && player.sends_left() == 0,
            "{play}"
        );
    }
}

#[test]
fn a_stage_that_doesnt_home_leaves_alarm_where_it_stands_on_its_session_recorded_on_the_simulator()
{
    let rig = Rig::played(&session(UNLOCKED));
    let player = rig.player();
    let ran = catch_unwind(AssertUnwindSafe(|| {
        // It opened in the alarm a probe left, by a client before it.
        assert_eq!(rig.reading().unwrap().state, StageState::Alarm);
        contract::stage::a_stage_that_doesnt_home_leaves_alarm_where_it_stands(&rig, WAIT);
    }));
    let play = play(UNLOCKED, &player);
    if let Err(failed) = ran {
        eprintln!("the play, to where the check failed: {play}");
        resume_unwind(failed);
    }
    assert!(
        player.mismatch().is_none() && player.sends_left() == 0,
        "{play}"
    );
}

#[test]
fn the_sessions_kept_are_clean_and_one_for_each_check() {
    for i in 0..KEPT {
        let check = sessions::check(i);
        let path = sessions::path(i);
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(
            clean_session(&text),
            text,
            "{}: grblHAL's words are left out, and its header says so",
            path.display()
        );
        assert!(text.contains(&format!("# {CLEANED}\n")) && !text.contains('\r'));
        let read = session(i);
        assert_eq!(read.links(), ['a'], "{}: one link", path.display());
        assert!(
            read.header.iter().any(|l| l.contains(check)),
            "{}: its header names its check",
            path.display()
        );
    }
    let kept = std::fs::read_dir(sessions::folder())
        .expect("the sessions' folder")
        .count();
    assert_eq!(
        kept, KEPT,
        "a session for each check, the unlock's too, and nothing else"
    );
}
