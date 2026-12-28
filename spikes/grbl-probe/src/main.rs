//! Runs every step of the probe on grblHAL's simulator, and writes the session.
//!
//! ```text
//! grbl-probe [--sim <folder>] [--port <port>] [--out <file>]
//! grbl-probe --clean <file>
//! ```
//!
//! The simulator is the first `.exe` in `--sim`, or where the owner unpacks it. It runs on
//! `--port`, or on a port the system picks, and a second one on another the system picks.
//! The session goes to `--out`, the spike's `session.txt` unless given.
//!
//! `--clean` starts no simulator: it rewrites a session written before
//! [`record::clean`], in place, as [`record::clean_session`] cleans it.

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
    if let Some(file) = opt("--clean") {
        let cleaned = fs::read_to_string(&file)
            .and_then(|text| fs::write(&file, record::clean_session(&text)));
        return match cleaned {
            Ok(()) => {
                println!("cleaned: {file}");
                ExitCode::SUCCESS
            }
            Err(why) => fail(&format!("couldn't clean {file}: {why}")),
        };
    }
    let dirs = opt("--sim").map_or_else(|| sim::folders(spike), |d| vec![PathBuf::from(d)]);
    let port = match opt("--port") {
        Some(p) => p
            .parse()
            .map_err(|_| "--port takes a number, such as 5006".to_string()),
        None => sim::free_port().map_err(|e| format!("no port to be had: {e}")),
    };
    let (exe, port) = match (sim::find(&dirs), port) {
        (Ok(exe), Ok(port)) => (exe, port),
        (Err(why), _) | (_, Err(why)) => return fail(&why),
    };
    let out = opt("--out").map_or_else(|| spike.join("session.txt"), PathBuf::from);
    let mut header = vec![
        "grbl-probe: P0.06's session with grblHAL's simulator, over TCP".to_string(),
        format!("started {}", record::utc_now()),
        format!(
            "simulator {}, on port {port}, and a second on a port the system picks",
            exe.display()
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
    header.push(record::CLEANED.into());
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
