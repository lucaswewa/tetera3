//! The probe's first steps on grblHAL's simulator, on a port the system picks. They run only
//! with `TETERA_GRBL_SIM=1`, and with the simulator where the owner unpacks it.

use grbl_probe::probe::{ANSWER, Probe};
use grbl_probe::record::{Recorder, SystemClock};
use grbl_probe::sim;
use std::path::Path;
use std::sync::Arc;

#[test]
fn the_simulator_greets_describes_itself_and_jogs() {
    if std::env::var("TETERA_GRBL_SIM").as_deref() != Ok("1") {
        eprintln!("skipped: set TETERA_GRBL_SIM=1 to run it on grblHAL's simulator");
        return;
    }
    let spike = Path::new(env!("CARGO_MANIFEST_DIR"));
    let exe = sim::find(&sim::folders(spike)).unwrap();
    let port = sim::free_port().unwrap();
    let work = spike.join("target").join(format!("sim-test-{port}"));
    let rec = Recorder::new(Arc::new(SystemClock::default()));
    let mut p = Probe::start(rec, &exe, &work, port).unwrap();
    p.greet().unwrap();
    p.build().unwrap();
    p.read_settings().unwrap();
    let refused: Vec<&String> = p.found.iter().filter(|f| f.contains("refused")).collect();
    assert!(refused.is_empty(), "{refused:?}");
    p.unlock().unwrap();
    let before = p.here().unwrap();
    assert_eq!(before.state, "Idle");
    let x = before.pos[0] + p.away;
    let sent = p.a.send(&format!("$J=G53 G21 X{x:.3} F300")).unwrap();
    let ok = p.answered(sent).unwrap();
    assert!(ok.starts_with("ok "), "{ok}");
    let end = p.arrived(ANSWER * 3, &mut Vec::new()).unwrap();
    assert_eq!(end.state, "Idle");
    let moved = (end.pos[0] - before.pos[0]) * p.away;
    assert!((moved - 1.0).abs() < 0.01, "moved {moved} mm");
}
