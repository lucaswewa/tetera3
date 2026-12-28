//! The TCP link: a controller over a loopback connection, on a port the system picks, to the
//! fake behind a bridge. The clock moves only past the greeting's listening, and then stays:
//! every wait after it ends by what it waits for. And the provider `grbl`'s stage over it, on
//! the system's clock, as the server makes it.

mod common;

use common::{ANSWER, NET, until};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use tetera_core::{Cancel, Clock, ErrorKind, SystemClock};
use tetera_ext_api::prelude::{Device, DeviceProvider, Devices, Setup, Values};
use tetera_ext_api::serde_json::{Value, json};
use tetera_grbl::{
    Address, Controller, FakeController, FakeOptions, GrblStages, Options, Recorder, Reply, State,
    TcpPort,
};
use tetera_hal::stage::StageState;

/// A TCP server on a port the system picks, bridging its one connection to the fake: what
/// comes in goes to the fake, and what the fake says goes back. The connection is shut once
/// the fake closes its end, and the fake's end once the connection ends.
fn bridge(fake: &FakeController) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let far = fake.connect();
    let thread = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("a connection");
        let from = stream.try_clone().expect("its other half");
        let near = far.clone();
        let up = std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            while let Ok(n) = (&from).read(&mut buf) {
                if n == 0 || near.write(&buf[..n]).is_err() {
                    break;
                }
            }
            near.close();
        });
        let mut buf = [0u8; 256];
        while let Ok(n) = far.read(&mut buf) {
            if n == 0 || (&stream).write_all(&buf[..n]).is_err() {
                break;
            }
        }
        let _ = stream.shutdown(Shutdown::Both);
        let _ = up.join();
    });
    (port, thread)
}

/// Connects over TCP to a fake behind a bridge, moving the clock past the greeting's
/// listening once the greeting waits for it.
fn connected() -> (
    common::Clocked,
    Controller,
    tetera_grbl::Greeting,
    JoinHandle<()>,
) {
    let clock = common::clock();
    let shared: Arc<dyn Clock> = Arc::new(clock.clone());
    let fake = FakeController::new(shared.clone(), FakeOptions::default());
    let (port, bridge) = bridge(&fake);
    let recorder = Recorder::new(shared);
    let options = Options {
        pace: None,
        ..Options::default()
    };
    let address = Address::Tcp {
        host: "127.0.0.1".into(),
        port,
    };
    let (controller, greeting) = std::thread::scope(|s| {
        let connect = s.spawn(|| {
            Controller::connect(&address, recorder.clone(), 'a', options, &Cancel::new())
        });
        // The fake's timer and the greeting's listening: only then does the clock move.
        assert!(clock.wait_for_waiters(2, NET), "the greeting listens");
        clock.advance(options.hello);
        connect.join().expect("connecting panicked")
    })
    .unwrap_or_else(|e| panic!("connecting: {e}"));
    (
        common::Clocked {
            clock,
            fake,
            recorder,
        },
        controller,
        greeting,
        bridge,
    )
}

#[test]
fn a_controller_over_tcp_is_greeted_and_answers_in_order() {
    let (bench, controller, greeting, bridge) = connected();
    assert!(greeting.extended);
    assert_eq!(greeting.report.state, State::Idle);
    assert_eq!(controller.buffer(), 1023);
    assert!(
        controller.name().starts_with("127.0.0.1:"),
        "{}",
        controller.name()
    );
    let lines = ["G53 G0 X-1", "G53 G0 Y-1", "$G", "G53 G0 Z-1"];
    let tickets = lines.map(|l| controller.send(l, ANSWER, &Cancel::new()).expect("sent"));
    let answers = tickets.map(|t| common::answer_in_time(&controller, t).expect("answered"));
    for (line, a) in lines.iter().zip(&answers) {
        assert_eq!((a.command.as_str(), a.reply), (*line, Reply::Ok));
    }
    assert_eq!(answers[2].lines.len(), 1, "{:?}", answers[2].lines);
    assert_eq!(&bench.fake.lines()[2..], lines);
    drop(controller);
    bridge.join().expect("the bridge ends with the connection");
}

#[test]
fn a_tcp_link_the_far_end_closes_is_lost_and_fails_what_waits() {
    let (bench, controller, _, bridge) = connected();
    // In a limit's alarm, a line waits unanswered until a reset.
    bench.fake.alarm(1);
    until("the alarm", || controller.alarm());
    let line = controller
        .send("G53 G0 X-1", ANSWER, &Cancel::new())
        .unwrap();
    bench.fake.close();
    let lost = until("the link lost", || controller.lost());
    assert_eq!(lost.why, "closed by the other end");
    let err = common::answered(&controller, line).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    let name = controller.name();
    let said = format!(
        "the link to {name} was lost before 'G53 G0 X-1' was answered: closed by the other end"
    );
    assert_eq!(err.to_string(), said);
    let err = controller.send("$G", ANSWER, &Cancel::new()).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("the link to {name} is lost: closed by the other end")
    );
    bridge.join().expect("the bridge ends");
}

#[test]
fn connecting_where_nothing_listens_fails_saying_where() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        listener.local_addr().expect("its address").port()
    };
    let err = TcpPort::connect("127.0.0.1", port, Duration::from_secs(10)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Hardware);
    let start = format!("couldn't connect to 127.0.0.1:{port}: ");
    assert!(err.to_string().starts_with(&start), "{err}");
}

/// The provider `grbl`'s settings for TCP to `port` on this computer, as a store gives them.
fn to_port(port: u16) -> Values {
    match json!({"host": "127.0.0.1", "port": port}) {
        Value::Object(values) => values,
        _ => unreachable!(),
    }
}

#[test]
fn the_provider_opens_a_stage_over_tcp_on_the_instruments_clock() {
    // The system's clock, as the server's: the greeting listens for half a second.
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let fake = FakeController::new(clock.clone(), FakeOptions::default());
    let (port, bridge) = bridge(&fake);
    let provider = GrblStages::new().expect("the provider");
    let devices = Devices::new();
    let setup = Setup::new(clock, to_port(port), &devices);
    let device = provider.create(&setup).unwrap_or_else(|e| panic!("{e}"));
    let Device::Stage(stage) = device else {
        panic!("not a stage");
    };
    let caps = stage.capabilities();
    assert_eq!(caps.model, "grblHAL 1.1f.20261215, tetera-grbl's fake");
    assert_eq!(stage.reading().expect("a reading").state, StageState::Idle);
    drop(stage);
    bridge.join().expect("the bridge ends with the stage");
}

#[test]
fn the_provider_fails_where_nothing_listens_saying_where() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        listener.local_addr().expect("its address").port()
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let provider = GrblStages::new().expect("the provider");
    let devices = Devices::new();
    let setup = Setup::new(clock, to_port(port), &devices);
    let Err(err) = provider.create(&setup) else {
        panic!("a stage where nothing listens");
    };
    assert_eq!(err.kind(), ErrorKind::Hardware);
    let start = format!("couldn't connect to 127.0.0.1:{port}: ");
    assert!(err.to_string().starts_with(&start), "{err}");
}
