//! The controller against the fake, on a manual clock: the greeting, the order of answers and
//! the buffer, an error's repeats, resets, homing, alarms, reports at a pace, and the link's
//! loss. No simulator, no port, no stage.

mod common;

use common::{ANSWER, Bench, answered, ms};
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind};
use tetera_grbl::record::Mark;
use tetera_grbl::{Event, FakeOptions, Homing, Options, RealTime, Reply, State};

fn no() -> Cancel {
    Cancel::new()
}

#[test]
fn a_controller_is_greeted_on_the_defaults_and_its_build_sets_the_buffer() {
    let bench = Bench::defaults();
    let greeting = bench.greet();
    assert!(greeting.extended, "grblHAL answers 0x87 with a full report");
    assert!(greeting.heard.is_empty(), "{:?}", greeting.heard);
    assert_eq!(greeting.welcome, None, "no welcome to count on");
    assert_eq!(greeting.report.state, State::Idle);
    assert_eq!(greeting.report.get("FW"), Some("grblHAL"));
    let build = &greeting.build;
    assert_eq!(build.version, "1.1f");
    assert_eq!(
        (build.blocks(), build.buffer(), build.axes()),
        (35, 1024, 3)
    );
    assert_eq!(greeting.settings.number(110).unwrap(), 500.0);
    assert_eq!(greeting.settings.axis(2).unwrap().travel, 200.0);
    let c = &bench.controller;
    assert_eq!((c.buffer(), c.axes()), (1023, 3));
    assert_eq!(bench.fake.lines(), ["$I+", "$$"]);
    // Nothing went before the hello had passed.
    let first = bench
        .recorder
        .entries()
        .into_iter()
        .find(|e| matches!(e.mark, Mark::Sent | Mark::RealTime))
        .expect("something sent");
    assert!(first.at >= ms(500), "{first}");
}

#[test]
fn grbl_is_greeted_with_a_question_mark_and_dollar_i_where_grblhals_ways_go_unanswered() {
    let bench = Bench::new(FakeOptions::grbl(), Options::default());
    let greeting = bench.greet();
    assert!(!greeting.extended);
    assert_eq!(greeting.report.state, State::Idle);
    assert_eq!(
        (greeting.build.version.as_str(), greeting.build.buffer()),
        ("1.1h", 128)
    );
    assert_eq!(bench.controller.buffer(), 127);
    assert_eq!(bench.fake.lines(), ["$I+", "$I", "$$"]);
}

#[test]
fn a_welcome_heard_on_connecting_is_kept_but_not_counted_on() {
    let fake = FakeOptions {
        welcome_on_connect: true,
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    let greeting = bench.greet();
    let welcome = greeting.welcome.expect("the welcome");
    assert_eq!(
        (welcome.firmware.as_str(), welcome.version.as_str()),
        ("GrblHAL", "1.1f")
    );
    assert_eq!(greeting.heard, ["GrblHAL 1.1f ['$' or '$HELP' for help]"]);
}

/// 40 short moves, 0.1 mm each at 60 mm/min.
fn short_moves() -> Vec<String> {
    (1..=40)
        .map(|i| format!("G53 G1 X{:.1} F60", -f64::from(i) / 10.0))
        .collect()
}

#[test]
fn lines_go_within_the_buffer_and_their_answers_come_in_order() {
    // Four blocks: the lines wait in the receive buffer for the planner.
    let fake = FakeOptions {
        blocks: 4,
        rx: 256,
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    assert_eq!(bench.controller.buffer(), 255);
    let lines = short_moves();
    let tickets = bench.drive(|c| {
        let send = |l: &String| c.send(l, ANSWER, &no()).expect("sent");
        lines.iter().map(send).collect::<Vec<_>>()
    });
    let answers = bench.drive(|c| {
        let answer = |t| c.answer(t, ANSWER, &no()).expect("answered");
        tickets.into_iter().map(answer).collect::<Vec<_>>()
    });
    for (line, a) in lines.iter().zip(&answers) {
        assert_eq!((&a.command, a.reply), (line, Reply::Ok));
    }
    assert!(answers.windows(2).all(|w| w[0].at <= w[1].at), "in order");
    let most = bench.fake.most_buffered();
    assert!(
        most > 200 && most <= 256,
        "the buffer was used, and no more: {most}"
    );
    assert_eq!(bench.fake.overflowed(), 0);
    assert_eq!(bench.controller.in_flight(), 0);
    bench.run_until("still", || (bench.fake.state() == "Idle").then_some(()));
    let x = bench.fake.position()[0];
    assert!((x + 4.0).abs() < 1e-9, "at the last line's X: {x}");
}

#[test]
fn a_buffer_said_to_be_bigger_than_it_is_overflows_and_the_fake_sees_it() {
    // Broken on purpose: `$I` says 1,024 bytes where there are 128.
    let fake = FakeOptions {
        blocks: 4,
        rx: 128,
        says_rx: Some(1024),
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let lines = short_moves();
    bench.drive(|c| {
        for line in &lines {
            if c.send(line, ms(2000), &no()).is_err() {
                break;
            }
        }
    });
    assert!(
        bench.fake.overflowed() > 0,
        "the fake's count of what it lost"
    );
}

#[test]
fn an_error_repeats_until_an_empty_line_or_a_dollar_command_clears_it() {
    // One block: a 2 s move holds the planner, so the two lines after it wait together.
    let fake = FakeOptions {
        blocks: 1,
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let c = &bench.controller;
    let tickets =
        ["G53 G1 X-2 F60", "G53 G1 X-1 M3", "G53 G0 X0"].map(|l| c.send(l, ANSWER, &no()).unwrap());
    let replies = bench.drive(|c| tickets.map(|t| c.answer(t, ANSWER, &no()).unwrap().reply));
    assert_eq!(replies, [Reply::Ok, Reply::Error(20), Reply::Repeated(20)]);
    // The next line goes after an empty line, so it is tried.
    let next = bench.drive(|c| c.command("G53 G0 X-1", ANSWER, &no()).unwrap());
    assert_eq!(next.reply, Reply::Ok);
    // An error in a later epoch: a `$` command clears it itself, so the line after it goes
    // with no empty line before it.
    let again = bench.drive(|c| c.command("G53 G1 X-1 M3", ANSWER, &no()).unwrap());
    assert_eq!(again.reply, Reply::Error(20));
    let gc = bench.drive(|c| c.command("$G", ANSWER, &no()).unwrap());
    assert_eq!(gc.lines, ["[GC:G0 G54 G17 G21 G90 G94 M5 M9 T0 F60 S0]"]);
    let after = bench.drive(|c| c.command("G53 G0 X-0.5", ANSWER, &no()).unwrap());
    assert_eq!(after.reply, Reply::Ok);
    let lines = bench.fake.lines();
    let sent: Vec<&str> = lines[2..].iter().map(String::as_str).collect();
    assert_eq!(
        sent,
        [
            "G53 G1 X-2 F60",
            "G53 G1 X-1 M3",
            "G53 G0 X0",
            "",
            "G53 G0 X-1",
            "G53 G1 X-1 M3",
            "$G",
            "G53 G0 X-0.5"
        ]
    );
    // An error answers as the controller's code says.
    let err = again.check().unwrap_err();
    assert!(err.to_string().contains("error 20"), "{err}");
}

#[test]
fn grbl_tries_the_lines_after_an_error() {
    let fake = FakeOptions {
        blocks: 1,
        ..FakeOptions::grbl()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let c = &bench.controller;
    let tickets =
        ["G53 G1 X-2 F60", "G53 G1 X-1 M3", "G53 G0 X0"].map(|l| c.send(l, ANSWER, &no()).unwrap());
    let replies = bench.drive(|c| tickets.map(|t| c.answer(t, ANSWER, &no()).unwrap().reply));
    assert_eq!(replies, [Reply::Ok, Reply::Error(20), Reply::Ok]);
}

#[test]
fn a_reset_fails_the_lines_waiting_and_one_while_moving_alarms() {
    let fake = FakeOptions {
        blocks: 1,
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let c = &bench.controller;
    let moving = c.send("G53 G1 X-5 F60", ANSWER, &no()).unwrap();
    let waiting = c.send("G53 G1 X-1 F60", ANSWER, &no()).unwrap();
    let first = bench.drive(|c| c.answer(moving, ANSWER, &no()).unwrap());
    assert_eq!(first.reply, Reply::Ok);
    let welcome = bench.drive(|c| c.reset(ANSWER, &no())).unwrap();
    assert_eq!(welcome.firmware, "GrblHAL");
    let err = answered(c, waiting).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Cancelled);
    assert_eq!(
        err.to_string(),
        "the controller was reset before it answered 'G53 G1 X-1 F60'"
    );
    assert_eq!(c.in_flight(), 0);
    assert_eq!(c.alarm(), Some(3), "a reset while moving");
    let refused = bench.drive(|c| c.command("G53 G0 X0", ANSWER, &no()).unwrap());
    assert_eq!(refused.reply, Reply::Error(9), "locked in alarm");
    let unlocked = bench.drive(|c| c.command("$X", ANSWER, &no()).unwrap());
    assert_eq!(
        (unlocked.reply, unlocked.lines),
        (Reply::Ok, vec!["[MSG:Caution: Unlocked]".to_string()])
    );
    bench.run_until("a report out of alarm", || {
        c.alarm().is_none().then_some(())
    });
}

#[test]
fn a_reset_that_brings_no_welcome_loses_the_link() {
    let bench = Bench::defaults();
    bench.greet();
    let c = &bench.controller;
    bench.fake.silent(true);
    let err = bench.drive(|c| c.reset(ms(1000), &no())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    assert_eq!(
        err.to_string(),
        "the fake controller: it sent no welcome within 1 s of a reset"
    );
    let lost = bench.run_until("the link lost", || c.lost());
    assert_eq!(lost.why, "it sent no welcome within 1 s of a reset");
}

#[test]
fn a_reset_while_still_keeps_the_position_and_alarms_nothing() {
    let bench = Bench::defaults();
    bench.greet();
    let c = &bench.controller;
    bench.drive(|c| c.command("G53 G0 X-3", ANSWER, &no()).unwrap());
    bench.run_until("still", || (bench.fake.state() == "Idle").then_some(()));
    bench.drive(|c| c.reset(ANSWER, &no())).unwrap();
    let r = bench.drive(|c| c.ask(ANSWER, &no())).unwrap();
    assert_eq!(
        (r.state, r.pos.clone()),
        (State::Idle, vec![-3.0, 0.0, 0.0])
    );
    assert_eq!(c.alarm(), None);
}

#[test]
fn no_report_is_due_while_it_homes_and_reports_come_again_after() {
    // Homing takes longer than the silence that loses the link.
    let fake = FakeOptions {
        homing: Duration::from_secs(5),
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let c = &bench.controller;
    let events = c.subscribe();
    let home = c.send("$H", ANSWER, &no()).unwrap();
    assert!(c.homing());
    bench.run_for(Duration::from_secs(3));
    assert_eq!(
        c.lost(),
        None,
        "the `?`s asked while it homes go unanswered"
    );
    assert!(c.homing());
    // An ask now waits for homing to end, past its own time.
    let report = bench.drive(|c| c.ask(ms(500), &no())).unwrap();
    assert_eq!(report.state, State::Idle);
    let answer = answered(c, home).unwrap();
    assert_eq!(answer.reply, Reply::Ok);
    assert!(!c.homing());
    assert_eq!(bench.fake.position(), [0.0, 0.0, 0.0]);
    let states: Vec<String> = events
        .try_iter()
        .filter_map(|e| match e {
            Event::Report { report, .. } => Some(report.state_text()),
            _ => None,
        })
        .collect();
    // One report says `Home`, pushed as homing began; none is answered while it homes.
    let homes = states.iter().filter(|s| *s == "Home").count();
    assert_eq!(homes, 1, "{states:?}");
    assert_eq!(
        states.last().map(String::as_str),
        Some("Idle"),
        "{states:?}"
    );
}

#[test]
fn a_reset_while_homing_alarms_and_fails_the_homing() {
    let bench = Bench::defaults();
    bench.fake.homing(&[Homing::Endless]);
    bench.greet();
    let c = &bench.controller;
    let home = c.send("$H", ANSWER, &no()).unwrap();
    bench.run_for(Duration::from_secs(1));
    bench.drive(|c| c.reset(ANSWER, &no())).unwrap();
    let err = answered(c, home).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Cancelled);
    assert_eq!(
        err.to_string(),
        "the controller was reset before it answered '$H'"
    );
    assert_eq!(c.alarm(), Some(6));
    assert!(
        !c.homing(),
        "the reset ended it, though the last report said Home"
    );
    let r = bench.run_until("a report after the reset", || {
        c.report().filter(|(_, r)| r.state != State::Home)
    });
    assert_eq!(r.1.state, State::Alarm);
}

#[test]
fn a_homing_that_fails_alarms_and_the_restart_after_it_fails_the_homing() {
    let bench = Bench::defaults();
    bench.fake.homing(&[Homing::Fails(9)]);
    bench.greet();
    let c = &bench.controller;
    let events = c.subscribe();
    let err = bench.drive(|c| c.command("$H", ANSWER, &no())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    assert_eq!(
        err.to_string(),
        "the controller restarted before it answered '$H'"
    );
    assert_eq!(c.alarm(), Some(9));
    let seen: Vec<Event> = events.try_iter().collect();
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::Alarm { code: 9, .. })),
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|e| matches!(e, Event::Reset { .. })),
        "{seen:?}"
    );
}

#[test]
fn homing_turned_off_is_refused() {
    let bench = Bench::defaults();
    bench.fake.set(22, "0");
    bench.greet();
    let a = bench.drive(|c| c.command("$H", ANSWER, &no()).unwrap());
    assert_eq!(a.reply, Reply::Error(5));
    assert!(!bench.controller.homing());
}

#[test]
fn a_limit_alarm_is_handed_on_and_only_reports_are_answered_until_a_reset() {
    let bench = Bench::defaults();
    bench.greet();
    let c = &bench.controller;
    let events = c.subscribe();
    bench.fake.alarm(1);
    bench.run_until("the alarm", || c.alarm().filter(|&a| a == 1));
    let line = c.send("G53 G0 X-1", ANSWER, &no()).unwrap();
    let err = bench
        .drive(|c| c.answer(line, ms(2000), &no()))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout);
    let r = bench.drive(|c| c.ask(ANSWER, &no())).unwrap();
    assert_eq!(r.state, State::Alarm);
    assert_eq!(c.lost(), None);
    bench.drive(|c| c.reset(ANSWER, &no())).unwrap();
    let err = answered(c, line).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Cancelled);
    let seen: Vec<Event> = events.try_iter().collect();
    assert!(
        seen.iter()
            .any(|e| matches!(e, Event::Alarm { code: 1, .. })),
        "{seen:?}"
    );
    let reset_to_continue = |e: &Event| matches!(e, Event::Message { key, value, .. } if key == "MSG" && value == "Reset to continue");
    assert!(seen.iter().any(reset_to_continue), "{seen:?}");
    let unlocked = bench.drive(|c| c.command("$X", ANSWER, &no()).unwrap());
    assert_eq!(unlocked.reply, Reply::Ok);
    bench.run_until("out of alarm", || c.alarm().is_none().then_some(()));
}

#[test]
fn soft_limits_once_homed_refuse_a_jog_past_the_travel_and_alarm_on_a_move() {
    let bench = Bench::defaults();
    bench.fake.set(20, "1");
    bench.greet();
    let c = &bench.controller;
    // Before homing they don't act, as the simulator's didn't: the jog is taken.
    let unhomed = bench.drive(|c| c.command("$J=G53 X5 F600", ANSWER, &no()).unwrap());
    assert_eq!(unhomed.reply, Reply::Ok);
    c.real_time(RealTime::JogCancel).unwrap();
    bench.run_until("still", || (bench.fake.state() == "Idle").then_some(()));
    let homed = bench.drive(|c| c.command("$H", ANSWER, &no()).unwrap());
    assert_eq!(homed.reply, Reply::Ok);
    let jog = bench.drive(|c| c.command("$J=G53 X5 F600", ANSWER, &no()).unwrap());
    assert_eq!(jog.reply, Reply::Error(15));
    let line = c.send("G53 G0 X5", ANSWER, &no()).unwrap();
    bench.run_until("the soft limit's alarm", || c.alarm().filter(|&a| a == 2));
    let err = bench
        .drive(|c| c.answer(line, ms(1000), &no()))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout, "no answer before a reset");
    bench.drive(|c| c.reset(ANSWER, &no())).unwrap();
    assert_eq!(c.alarm(), Some(2));
}

#[test]
fn a_motion_can_wait_to_start_idle_meanwhile_and_held_or_cancelled_there() {
    let fake = FakeOptions {
        start_after: ms(300),
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let c = &bench.controller;
    let ask = || bench.drive(|c| c.ask(ANSWER, &no()).unwrap());
    // A move, answered at once: idle until it starts, its block counted in `Bf`.
    let ok = bench.drive(|c| c.command("G53 G0 X-1", ANSWER, &no()).unwrap());
    assert_eq!(ok.reply, Reply::Ok);
    let r = ask();
    assert_eq!((r.state, r.pos[0]), (State::Idle, 0.0), "{r:?}");
    assert_eq!(r.buffer.map(|bf| bf.blocks), Some(34), "{r:?}");
    bench.run_for(ms(300));
    assert_eq!(ask().state, State::Run);
    bench.run_until("still", || (bench.fake.state() == "Idle").then_some(()));
    // A jog waiting to start is cancelled by 0x85, and never moves.
    let jog = bench.drive(|c| c.command("$J=G53 X-5 F600", ANSWER, &no()).unwrap());
    assert_eq!(jog.reply, Reply::Ok);
    c.real_time(RealTime::JogCancel).unwrap();
    bench.run_for(ms(600));
    let r = ask();
    assert_eq!((r.state, r.pos[0]), (State::Idle, -1.0), "{r:?}");
    // A move waiting to start is held there, at `Hold:0`, and resumes.
    let back = bench.drive(|c| c.command("G53 G0 X0", ANSWER, &no()).unwrap());
    assert_eq!(back.reply, Reply::Ok);
    c.real_time(RealTime::Hold).unwrap();
    bench.run_for(ms(600));
    let r = ask();
    assert!(r.is(State::Hold, Some(0)), "{r:?}");
    assert_eq!(r.pos[0], -1.0);
    c.real_time(RealTime::Resume).unwrap();
    bench.run_until("back", || (bench.fake.position()[0] == 0.0).then_some(()));
}

#[test]
fn a_jog_is_cancelled_and_a_hold_stops_a_move_that_resumes() {
    let bench = Bench::defaults();
    bench.greet();
    let c = &bench.controller;
    let pace = ms(50);
    let jog = bench.drive(|c| c.command("$J=G53 X-10 F600", ANSWER, &no()).unwrap());
    assert_eq!(jog.reply, Reply::Ok);
    let r = bench
        .drive(|c| {
            c.until(ANSWER, pace, &no(), |r| {
                r.state == State::Jog && r.pos[0] < -2.0
            })
        })
        .unwrap();
    assert!(r.feed.is_some_and(|f| f > 0.0), "{r:?}");
    c.real_time(RealTime::JogCancel).unwrap();
    let r = bench
        .drive(|c| c.until(ANSWER, pace, &no(), |r| r.state == State::Idle))
        .unwrap();
    let x = r.pos[0];
    assert!(x > -10.0 && x < -2.0, "stopped short: {x}");
    // A hold slows, `Hold:1`, then stops, `Hold:0`; a resume takes the move to its end.
    let to = x - 13.0;
    bench.drive(|c| {
        c.command(&format!("G53 G1 X{to:.3} F600"), ANSWER, &no())
            .unwrap()
    });
    bench
        .drive(|c| {
            c.until(ANSWER, pace, &no(), |r| {
                r.state == State::Run && r.pos[0] < x - 1.0
            })
        })
        .unwrap();
    c.real_time(RealTime::Hold).unwrap();
    let mut states = Vec::new();
    let held = bench
        .drive(|c| {
            c.until(ANSWER, pace, &no(), |r| {
                states.push(r.state_text());
                r.is(State::Hold, Some(0))
            })
        })
        .unwrap();
    assert!(states.contains(&"Hold:1".to_string()), "{states:?}");
    assert!(held.pos[0] > to, "stopped before its end: {held:?}");
    c.real_time(RealTime::Resume).unwrap();
    let r = bench
        .drive(|c| c.until(ANSWER, pace, &no(), |r| r.state == State::Idle))
        .unwrap();
    assert!((r.pos[0] - to).abs() < 1e-3, "{r:?}");
}

#[test]
fn reports_are_asked_for_at_a_pace_faster_while_it_moves() {
    let bench = Bench::defaults();
    bench.greet();
    let asked = || {
        bench
            .fake
            .real_time()
            .iter()
            .filter(|&&b| b == b'?')
            .count()
    };
    let before = asked();
    bench.run_for(Duration::from_secs(10));
    let still = asked() - before;
    assert!((9..=11).contains(&still), "{still} in 10 s while still");
    let before = asked();
    // 4 mm at 60 mm/min: 4 s.
    bench.drive(|c| c.command("G53 G1 X-4 F60", ANSWER, &no()).unwrap());
    bench.run_until("still", || (bench.fake.state() == "Idle").then_some(()));
    let moving = asked() - before;
    assert!(moving >= 15, "{moving} in 4 s while moving");
    let c = &bench.controller;
    let pos = c.machine_pos().unwrap();
    assert!((pos[0] + 4.0).abs() < 0.2, "{pos:?}");
}

#[test]
fn a_controller_fallen_silent_loses_the_link() {
    let bench = Bench::defaults();
    bench.greet();
    let c = &bench.controller;
    let events = c.subscribe();
    let silenced = bench.clock.now();
    bench.fake.silent(true);
    let line = c.send("G53 G0 X-1", ANSWER, &no()).unwrap();
    let lost = bench.run_until("the link lost", || c.lost());
    assert_eq!(lost.why, "it answered no ? for 2 s");
    let after = lost.at.saturating_since(silenced);
    assert!(after >= ms(2000) && after <= ms(3500), "{after:?}");
    let err = answered(c, line).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    assert_eq!(
        err.to_string(),
        "the link to the fake controller was lost before 'G53 G0 X-1' was answered: it answered no ? for 2 s"
    );
    let err = c.send("$G", ANSWER, &no()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "the link to the fake controller is lost: it answered no ? for 2 s"
    );
    assert!(events.try_iter().any(|e| matches!(e, Event::Lost(_))));
    let noted =
        bench.recorder.entries().into_iter().any(|e| {
            e.mark == Mark::Note && e.text == "closing the link: it answered no ? for 2 s"
        });
    assert!(noted, "the session says why");
}

#[test]
fn without_a_pace_nothing_is_asked_and_silence_loses_nothing() {
    let options = Options {
        pace: None,
        ..Options::default()
    };
    let bench = Bench::new(FakeOptions::default(), options);
    bench.greet();
    let asked = bench.fake.real_time().len();
    bench.fake.silent(true);
    bench.run_for(Duration::from_secs(10));
    assert_eq!(bench.fake.real_time().len(), asked);
    assert_eq!(bench.controller.lost(), None);
}

#[test]
fn the_link_is_lost_when_the_far_end_closes_it_or_its_reads_fail() {
    let closed = Bench::defaults();
    closed.greet();
    closed.fake.close();
    let lost = closed.run_until("the link lost", || closed.controller.lost());
    assert_eq!(lost.why, "closed by the other end");
    let failed = Bench::defaults();
    failed.greet();
    failed.fake.fail_reads("the cable came out");
    let lost = failed.run_until("the link lost", || failed.controller.lost());
    assert_eq!(lost.why, "the cable came out");
}

#[test]
fn a_write_that_fails_loses_the_link() {
    let bench = Bench::defaults();
    bench.greet();
    bench.fake.fail_writes(Some("the port is gone"));
    let err = bench.drive(|c| c.command("$G", ANSWER, &no())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    assert!(
        err.to_string().contains("a write failed: the port is gone"),
        "{err}"
    );
    let lost = bench.run_until("the link lost", || bench.controller.lost());
    assert_eq!(lost.why, "a write failed: the port is gone");
}

#[test]
fn a_line_longer_than_the_buffer_is_refused_before_it_goes() {
    let bench = Bench::new(FakeOptions::grbl(), Options::default());
    bench.greet();
    let long = format!("G53 G0 X-1 ({})", "a".repeat(120));
    let err = bench.drive(|c| c.send(&long, ANSWER, &no())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);
    assert!(
        err.to_string()
            .ends_with("is longer than the controller's buffer, 127 bytes"),
        "{err}"
    );
}

#[test]
fn a_controller_greeted_in_a_limits_alarm_says_so() {
    let bench = Bench::defaults();
    bench.fake.alarm(1);
    let err = bench.drive(|c| c.greet(&no())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    let said = err.to_string();
    assert!(
        said.starts_with("the fake controller is in alarm 1, "),
        "{said}"
    );
    assert!(
        said.ends_with(", and answers only reports until it is reset"),
        "{said}"
    );
}

#[test]
fn a_line_with_a_real_time_character_is_refused_before_it_goes() {
    let bench = Bench::defaults();
    bench.greet();
    let err = bench.controller.send("G4 P0?", ANSWER, &no()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);
    assert_eq!(bench.fake.lines(), ["$I+", "$$"]);
}

#[test]
fn a_controller_restarting_on_its_own_fails_what_waits_for_an_answer() {
    let fake = FakeOptions {
        blocks: 1,
        ..FakeOptions::default()
    };
    let bench = Bench::new(fake, Options::default());
    bench.greet();
    let c = &bench.controller;
    let events = c.subscribe();
    let moving = c.send("G53 G1 X-5 F60", ANSWER, &no()).unwrap();
    let waiting = c.send("G53 G1 X-1 F60", ANSWER, &no()).unwrap();
    bench.drive(|c| c.answer(moving, ANSWER, &no()).unwrap());
    bench.fake.reboot();
    bench.run_until("the welcome", || (c.welcome().1 == 1).then_some(()));
    let err = answered(c, waiting).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    assert_eq!(
        err.to_string(),
        "the controller restarted before it answered 'G53 G1 X-1 F60'"
    );
    assert!(events.try_iter().any(|e| matches!(e, Event::Reset { .. })));
    assert_eq!(c.in_flight(), 0);
}

#[test]
fn a_line_that_cant_be_read_is_handed_on_saying_why() {
    let bench = Bench::defaults();
    bench.greet();
    let events = bench.controller.subscribe();
    bench.fake.push("<Idle|MPos:1,2>");
    let why = bench.run_until("the refusal", || {
        events.try_iter().find_map(|e| match e {
            Event::Refused { text, why, .. } => Some((text, why)),
            _ => None,
        })
    });
    assert_eq!(
        why,
        ("<Idle|MPos:1,2>".into(), "MPos: 2 values, not 3".into())
    );
    assert_eq!(bench.controller.lost(), None);
}

#[test]
fn a_message_pushed_is_handed_on_and_an_answer_to_no_line_is_counted() {
    let bench = Bench::defaults();
    bench.greet();
    let c = &bench.controller;
    let events = c.subscribe();
    bench.fake.push("[MSG:Pgm End]");
    bench.fake.push("ok");
    bench.run_until("the stray", || (c.strays() == 1).then_some(()));
    let seen: Vec<Event> = events.try_iter().collect();
    let message = |e: &Event| matches!(e, Event::Message { key, value, .. } if key == "MSG" && value == "Pgm End");
    assert!(seen.iter().any(message), "{seen:?}");
}
