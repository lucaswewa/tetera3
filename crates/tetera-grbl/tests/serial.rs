//! A controller on a serial port, greeted: only when `TETERA_GRBL_SERIAL` names the port,
//! such as `COM3`. It asks for reports, the build and the settings, and moves nothing.

use std::sync::Arc;
use tetera_core::{Cancel, Clock, SystemClock};
use tetera_grbl::{Address, Controller, Options, Recorder};

#[test]
fn a_controller_on_a_serial_port_is_greeted() {
    let Ok(name) = std::env::var("TETERA_GRBL_SERIAL") else {
        eprintln!("TETERA_GRBL_SERIAL names no port: nothing opened");
        return;
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let recorder = Recorder::new(clock);
    let address = Address::Serial {
        name,
        baud: Address::BAUD,
    };
    let connected = Controller::connect(
        &address,
        recorder.clone(),
        'a',
        Options::default(),
        &Cancel::new(),
    );
    for entry in recorder.entries() {
        eprintln!("{entry}");
    }
    let (controller, greeting) = connected.unwrap_or_else(|e| panic!("{e}"));
    eprintln!("{greeting:#?}");
    assert!(greeting.build.axes() >= 1, "{:?}", greeting.build);
    assert_eq!(controller.lost(), None);
}
