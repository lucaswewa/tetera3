//! Runs every step of the probe on grblHAL's simulator, and writes the session.
//!
//! ```text
//! grbl-probe [--sim <folder>] [--port <port>] [--out <file>]
//! ```
//!
//! The simulator is the first `.exe` in `--sim`, or where the owner unpacks it. It runs on
//! `--port`, 5006 unless given, and a second one on the port after. The session goes to
//! `--out`, the spike's `session.txt` unless given.

use grbl_probe::probe::Probe;
use grbl_probe::record::{self, Recorder, SystemClock};
use grbl_probe::sim;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::{env, fs};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let opt = |name: &str| Some(args.get(args.iter().position(|a| a == name)? + 1)?.clone());
    let spike = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dirs = opt("--sim").map_or_else(|| sim::folders(spike), |d| vec![PathBuf::from(d)]);
    let (exe, port) = match (
        sim::find(&dirs),
        opt("--port").map_or(Ok(5006), |p| p.parse()),
    ) {
        (Ok(exe), Ok(port)) => (exe, port),
        (Err(why), _) => return fail(&why),
        (_, Err(_)) => return fail("--port takes a number, such as 5006"),
    };
    let out = opt("--out").map_or_else(|| spike.join("session.txt"), PathBuf::from);
    let mut header = vec![
        "grbl-probe: P0.06's session with grblHAL's simulator, over TCP".to_string(),
        format!("started {}", record::utc_now()),
        format!(
            "simulator {}, on port {port}, and a second on {}",
            exe.display(),
            port + 1
        ),
    ];
    let folder = exe.parent().unwrap_or(spike);
    header.extend(
        sim::files(folder, &["exe", "zip"])
            .iter()
            .map(|(n, size)| format!("  {n}: {size} bytes")),
    );
    header.push(
        "each line: seconds since the start; the link, a (b and c are others); a mark,".into(),
    );
    header.push(
        "> a line sent, * a real-time byte sent, < a line received, # a note; the text".into(),
    );
    // The folders the simulators ran in last time are the probe's own.
    let work = spike.join("target").join("sim-run");
    let _ = fs::remove_dir_all(&work);
    let rec = Recorder::new(Arc::new(SystemClock::default()));
    let found = match Probe::start(rec.clone(), &exe, &work, port) {
        Ok(mut probe) => {
            probe.run();
            probe.found
        }
        Err(why) => vec![format!("the simulator didn't start: {why}")],
    };
    let written = fs::File::create(&out).and_then(|mut f| rec.write(&mut f, &header));
    for line in &found {
        println!("{line}");
    }
    match written {
        Ok(()) => println!("session: {}", out.display()),
        Err(why) => return fail(&format!("couldn't write {}: {why}", out.display())),
    }
    ExitCode::SUCCESS
}

fn fail(why: &str) -> ExitCode {
    eprintln!("grbl-probe: {why}");
    ExitCode::FAILURE
}
