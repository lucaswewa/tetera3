//! Sessions: recorded against the fake, written to a file and read back, and played back to
//! the controller, at once or as recorded; a hand-written grblHAL session played through the
//! controller; and the parsers on every line of the sessions there are, P0.06's among them
//! once it has recorded one.

mod common;

use common::{ANSWER, Bench, Played, ms, session_of};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tetera_core::{Cancel, ErrorKind};
use tetera_grbl::parse::{self, Line};
use tetera_grbl::record::Mark;
use tetera_grbl::{
    Controller, FakeOptions, Options, RealTime, Recorder, Reply, Session, State, Timing,
};

fn no() -> Cancel {
    Cancel::new()
}

/// No pace: a session plays back only what was asked.
fn unpaced() -> Options {
    Options {
        pace: None,
        ..Options::default()
    }
}

/// What a script saw, as text, to compare a run with its play-back.
fn script(c: &Controller) -> Vec<String> {
    let mut seen = Vec::new();
    for line in ["G53 G0 X-1", "$G", "G53 G1 X-1 M3", "G53 G0 Y-1", "$X"] {
        let a = c.command(line, ANSWER, &no()).expect("answered");
        seen.push(format!("{line}: {:?} {:?}", a.reply, a.lines));
    }
    let r = c.ask(ANSWER, &no()).expect("a report");
    seen.push(format!("{} {:?}", r.state_text(), r.pos));
    let welcome = c.reset(ANSWER, &no()).expect("a welcome");
    seen.push(format!("{welcome:?}"));
    let r = c.ask_full(ANSWER, &no()).expect("a full report");
    seen.push(format!("{} {:?}", r.state_text(), r.get("FW")));
    seen
}

#[test]
fn a_session_recorded_against_the_fake_plays_back_the_same_exchanges() {
    let bench = Bench::new(FakeOptions::default(), unpaced());
    let greeting = bench.greet();
    let seen = bench.drive(script);
    let session = session_of(&bench.recorder, &[]);
    assert_eq!(session.links(), ['a']);
    let played = Played::new(&session, Timing::AtOnce);
    let again = played.greet();
    assert_eq!(
        (&again.report, &again.build, &again.settings, again.extended),
        (
            &greeting.report,
            &greeting.build,
            &greeting.settings,
            greeting.extended
        )
    );
    assert_eq!(played.drive(script), seen);
    assert_eq!(played.player.mismatch(), None);
    assert!(played.player.finished(), "{:?}", played.player.played());
    // The play-back's own session received what the session did.
    assert_eq!(
        session_of(&played.recorder, &[]).received('a'),
        session.received('a')
    );
}

#[test]
fn a_write_the_session_didnt_send_is_a_mismatch_that_loses_the_link() {
    let bench = Bench::new(FakeOptions::default(), unpaced());
    bench.greet();
    bench.drive(|c| c.command("G53 G0 X-1", ANSWER, &no()).unwrap());
    let session = session_of(&bench.recorder, &[]);
    let n = session
        .entries
        .iter()
        .filter(|e| e.mark != Mark::Note)
        .count()
        - 1;
    let played = Played::new(&session, Timing::AtOnce);
    played.greet();
    let err = played
        .drive(|c| c.command("G53 G0 X-2", ANSWER, &no()))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    let mismatch = played.player.mismatch().expect("a mismatch");
    assert_eq!(
        mismatch,
        format!("entry {n} of the link was '> G53 G0 X-1', and 'G53 G0 X-2\\x0a' was written")
    );
    assert!(err.to_string().contains(&mismatch), "{err}");
    let lost = played.run_until("the link lost", || played.controller.lost());
    assert_eq!(lost.why, format!("a write failed: {mismatch}"));
}

#[test]
fn a_write_after_the_session_ended_is_a_mismatch() {
    let bench = Bench::new(FakeOptions::default(), unpaced());
    bench.greet();
    let session = session_of(&bench.recorder, &[]);
    let played = Played::new(&session, Timing::AtOnce);
    played.greet();
    assert!(played.player.finished());
    let err = played
        .drive(|c| c.command("$G", ANSWER, &no()))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    assert_eq!(
        played.player.mismatch().as_deref(),
        Some("the session has ended, and '$G\\x0a' was written")
    );
}

#[test]
fn a_session_played_as_recorded_answers_as_late_as_it_did() {
    // Homing takes 2 s: its answer comes 2 s after the line.
    let bench = Bench::new(FakeOptions::default(), unpaced());
    bench.greet();
    let homed = bench.drive(|c| c.command("$H", ANSWER, &no()).unwrap());
    let took = homed.at.saturating_since(homed.sent);
    assert!(
        took >= Duration::from_secs(2) && took < ms(2100),
        "{took:?}"
    );
    let session = session_of(&bench.recorder, &[]);
    let played = Played::new(&session, Timing::AsRecorded);
    played.greet();
    let again = played.drive(|c| c.command("$H", ANSWER, &no()).unwrap());
    let took_again = again.at.saturating_since(again.sent);
    assert!(
        took_again >= took && took_again <= took + ms(20),
        "{took_again:?} against {took:?}"
    );
    assert!(played.player.finished());
}

/// A file for this test alone, in the target's directory for tests' files.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    dir.join(format!("{name}-{}.session", std::process::id()))
}

#[test]
fn a_session_written_to_a_file_as_it_goes_reads_back_as_it_was() {
    let path = scratch("a-session-written-to-a-file");
    let header = vec!["the fake, on the defaults".to_string()];
    let bench = Bench::recording(FakeOptions::default(), unpaced(), |clock| {
        Recorder::file(clock, &path, &header, usize::MAX).expect("a file")
    });
    bench.greet();
    bench.drive(|c| c.command("G53 G0 X-1", ANSWER, &no()).unwrap());
    bench.drive(|c| c.ask(ANSWER, &no()).unwrap());
    let kept: Vec<String> = bench
        .recorder
        .entries()
        .iter()
        .map(ToString::to_string)
        .collect();
    let read = Session::read(&path).expect("read back");
    let entries: Vec<String> = read.entries.iter().map(ToString::to_string).collect();
    assert_eq!(entries, kept);
    assert_eq!(
        read.header,
        [
            "tetera-grbl's session, started 2026-12-25T09:00:00Z",
            "the fake, on the defaults"
        ]
    );
    assert_eq!(bench.recorder.failed(), None);
    let _ = std::fs::remove_file(&path);
}

/// The hand-written session, after grblHAL's documentation.
fn grblhal() -> Session {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grblhal.session");
    Session::read(&path).unwrap_or_else(|e| panic!("{e}"))
}

/// Every line `link` of `session` received, read: none refused.
fn read_all(session: &Session, link: char) -> Vec<Line> {
    let lines = session.received(link);
    let axes = axes_of(&lines);
    let read = |text: &String| {
        parse::line(text, axes).unwrap_or_else(|r| panic!("'{text}' was refused: {r}"))
    };
    lines.iter().map(read).collect()
}

/// The axes a session's lines say it has: by the build's `[AXS:` or `[OPT:`, else by the first
/// report's position.
fn axes_of(lines: &[String]) -> usize {
    let by_axs = lines.iter().find_map(|l| {
        let n = l.strip_prefix("[AXS:")?.split(':').next()?;
        n.parse().ok()
    });
    let by_opt = || {
        lines.iter().find_map(|l| {
            let opt = l.strip_prefix("[OPT:")?.strip_suffix(']')?;
            opt.split(',').nth(3)?.parse().ok()
        })
    };
    let by_report = || {
        lines.iter().find_map(|l| {
            let field = l
                .split('|')
                .find(|f| f.starts_with("MPos:") || f.starts_with("WPos:"))?;
            Some(field.split(',').count())
        })
    };
    by_axs.or_else(by_opt).or_else(by_report).unwrap_or(3)
}

#[test]
fn every_line_of_the_hand_written_session_is_read() {
    let session = grblhal();
    let lines = read_all(&session, 'a');
    let count = |f: fn(&Line) -> bool| lines.iter().filter(|l| f(l)).count();
    assert_eq!(count(|l| matches!(l, Line::Report(_))), 11);
    assert_eq!(count(|l| matches!(l, Line::Setting { .. })), 34);
    assert_eq!(count(|l| matches!(l, Line::Ok)), 8);
    assert_eq!(count(|l| matches!(l, Line::Message { .. })), 13);
    assert_eq!(count(|l| matches!(l, Line::Error(20))), 1);
    assert_eq!(count(|l| matches!(l, Line::Alarm(1))), 1);
    assert_eq!(count(|l| matches!(l, Line::Welcome(_))), 1);
    assert_eq!(count(|l| matches!(l, Line::Other(_))), 0, "{lines:?}");
    assert_eq!(lines.len(), 69);
}

#[test]
fn the_hand_written_session_plays_through_the_controller() {
    let played = Played::new(&grblhal(), Timing::AtOnce);
    let greeting = played.greet();
    assert!(greeting.extended);
    assert_eq!(greeting.report.get("FW"), Some("grblHAL"));
    assert_eq!(greeting.report.wcs.as_deref(), Some("G54"));
    let build = &greeting.build;
    assert_eq!(build.version, "1.1f");
    assert_eq!(
        (build.blocks(), build.buffer(), build.axes()),
        (35, 1024, 3)
    );
    assert!(build.has("HOME"), "{build:?}");
    assert_eq!(greeting.settings.axis(1).unwrap().travel, 200.0);
    let c = &played.controller;
    assert_eq!(c.buffer(), 1023);
    let state = |c: &Controller| c.ask(ANSWER, &no()).unwrap().state_text();
    let steps = played.drive(|c| {
        let mut seen = Vec::new();
        let mut say = |s: String| seen.push(s);
        say(format!(
            "{:?}",
            c.command("G53 G1 X-1.25 F600", ANSWER, &no())
                .unwrap()
                .reply
        ));
        say(state(c));
        c.real_time(RealTime::Hold).unwrap();
        say(state(c));
        say(state(c));
        c.real_time(RealTime::Resume).unwrap();
        say(state(c));
        say(format!(
            "{:?}",
            c.command("$J=G91 X1 F600", ANSWER, &no()).unwrap().reply
        ));
        say(state(c));
        c.real_time(RealTime::JogCancel).unwrap();
        say(state(c));
        say(format!(
            "{:?}",
            c.command("G1 X1 M3", ANSWER, &no()).unwrap().reply
        ));
        say(format!("{:?}", c.command("", ANSWER, &no()).unwrap().reply));
        let gc = c.command("$G", ANSWER, &no()).unwrap();
        say(format!("{:?} {:?}", gc.reply, gc.lines));
        let home = c.command("$H", ANSWER, &no()).unwrap();
        say(format!("{:?} {}", home.reply, c.homing()));
        say(state(c));
        seen
    });
    assert_eq!(
        steps,
        [
            "Ok",
            "Run",
            "Hold:1",
            "Hold:0",
            "Idle",
            "Ok",
            "Jog",
            "Idle",
            "Error(20)",
            "Ok",
            "Ok [\"[GC:G0 G54 G17 G21 G90 G94 M5 M9 T0 F600 S0]\"]",
            "Ok false",
            "Idle"
        ]
    );
    // The limit's alarm came unasked.
    played.run_until("the alarm", || c.alarm().filter(|&a| a == 1));
    let r = played.drive(|c| c.ask(ANSWER, &no())).unwrap();
    assert_eq!((r.state, r.pins.as_deref()), (State::Alarm, Some("X")));
    let welcome = played.drive(|c| c.reset(ANSWER, &no())).unwrap();
    assert_eq!(welcome.firmware, "GrblHAL");
    let full = played.drive(|c| c.ask_full(ANSWER, &no())).unwrap();
    assert_eq!((full.state, full.sub), (State::Alarm, Some(1)));
    let unlocked = played.drive(|c| c.command("$X", ANSWER, &no())).unwrap();
    assert_eq!(unlocked.reply, Reply::Ok);
    assert_eq!(unlocked.lines, ["[MSG:Caution: Unlocked]"]);
    assert!(played.player.finished(), "{:?}", played.player.played());
    assert_eq!(played.player.mismatch(), None);
}

#[test]
fn p0_06s_session_on_the_simulator_is_read_where_there_is_one() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spikes/grbl-probe/session.txt");
    if !path.exists() {
        // The spike writes it there once it has run against grblHAL's simulator.
        eprintln!(
            "no session at {}: P0.06 hasn't recorded one yet",
            path.display()
        );
        return;
    }
    let session = Session::read(&path).unwrap_or_else(|e| panic!("{e}"));
    for link in session.links() {
        let lines = read_all(&session, link);
        assert!(!lines.is_empty(), "link {link} received nothing");
    }
}
