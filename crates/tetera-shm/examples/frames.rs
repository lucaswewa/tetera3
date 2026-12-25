//! Frames through a worker, as P2.11's workers will take them (ADR-0027). A full frame of the
//! MIChrome 20, 5,472 × 3,648 of 12 bits in 16, is copied into a region of a ring. A worker,
//! this example started again and put in the workers' job, opens the region by its name and
//! length alone, to read, and inverts it into another region, opened to write. The host reads
//! that back and checks every sample. It does so twice: into two new regions, and into the
//! same two, released and taken again, as frames in flight are. It prints the time each step
//! takes, for the notes.
//!
//! Run it with `cargo run --release -p tetera-shm --example frames`; `-- --smoke` takes a small
//! frame, to check that it runs. The worker here is Rust, and copies the frame out and back in;
//! a Python worker maps both regions as NumPy arrays instead, and copies nothing (P2.11).

use std::io::{self, BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;
use tetera_core::{Clock, Error, Result, SystemClock};
use tetera_shm::{Access, Job, Mapping, Ring};

/// The MIChrome 20's full frame.
const FULL: (usize, usize) = (5_472, 3_648);

/// The largest sample of 12 bits.
const TOP: u16 = 4_095;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [role, given, made, samples] = args.as_slice()
        && role == "--worker"
    {
        let samples = samples
            .parse()
            .map_err(|_| Error::invalid_argument(format!("{samples} is no number of samples")))?;
        return worker(given, made, samples);
    }
    let smoke = args.iter().any(|a| a == "--smoke");
    let (width, height) = if smoke { (640, 480) } else { FULL };
    let frame: Vec<u16> = (0..width * height).map(|i| (i % 4_096) as u16).collect();
    println!(
        "A frame of {width} × {height}, 12 bits in 16: {} bytes, in a {} build",
        size_of_val(frame.as_slice()),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    let clock = SystemClock::new();
    let job = Job::new()?;
    let ring = Ring::new(2)?;
    // Where frames come back to, kept, as a pool's frames are (ADR-0006).
    let mut back = vec![0_u16; frame.len()];
    println!("Into two new regions:");
    through(&clock, &job, &ring, &frame, &mut back)?;
    println!("Into the same two, released and taken again:");
    through(&clock, &job, &ring, &frame, &mut back)?;
    println!("The ring made {} regions in all.", ring.stats().made);
    Ok(())
}

/// One frame through a worker in `job`, in two regions of `ring`: the input, written here, and
/// the output, read back into `back` and checked.
fn through(
    clock: &SystemClock,
    job: &Job,
    ring: &Ring,
    frame: &[u16],
    back: &mut [u16],
) -> Result<()> {
    let bytes = size_of_val(frame);
    let started = clock.now();
    let mut given = ring.take(bytes)?;
    let made = ring.take(bytes)?;
    let taken = clock.now().saturating_since(started);
    let started = clock.now();
    given.write(0, frame)?;
    let write = clock.now().saturating_since(started);
    println!(
        "  taken in {}, and the frame written in {}",
        ms(taken),
        ms(write)
    );

    let started = clock.now();
    let mut worker = Command::new(std::env::current_exe().map_err(failed)?)
        .args(["--worker", given.name(), made.name()])
        .arg(frame.len().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    // Put in the job before it is told to go, so that it is in it while it can still run.
    job.assign(&worker)?;
    writeln!(worker.stdin.take().expect("piped")).map_err(failed)?;
    let mut said = String::new();
    BufReader::new(worker.stdout.take().expect("piped"))
        .read_line(&mut said)
        .map_err(failed)?;
    let ended = worker.wait().map_err(failed)?;
    let whole = clock.now().saturating_since(started);
    if !ended.success() {
        return Err(Error::internal(format!("the worker ended with {ended}")));
    }
    println!(
        "  {} ({} with the worker's own start)",
        said.trim(),
        ms(whole)
    );

    let started = clock.now();
    made.read(0, back)?;
    let read = clock.now().saturating_since(started);
    if back
        .iter()
        .zip(frame)
        .any(|(&got, &sample)| got != TOP - sample)
    {
        return Err(Error::internal("the samples aren't what they should be"));
    }
    println!(
        "  read back in {}, every sample right: {} in and out of the regions",
        ms(read),
        ms(write + read)
    );
    Ok(())
}

/// The worker's half: once the host says to go, it opens `given` to read and `made` to write,
/// by their names and the frame's length alone, inverts the one into the other, and says how
/// long each took.
fn worker(given: &str, made: &str, samples: usize) -> Result<()> {
    let clock = SystemClock::new();
    let mut go = String::new();
    io::stdin().read_line(&mut go).map_err(failed)?;
    let bytes = samples * size_of::<u16>();
    let started = clock.now();
    let input = Mapping::open(given, bytes, Access::Read)?;
    let mut output = Mapping::open(made, bytes, Access::Write)?;
    let opened = clock.now().saturating_since(started);
    let started = clock.now();
    let mut frame = vec![0_u16; samples];
    input.read(0, &mut frame)?;
    for sample in &mut frame {
        *sample = TOP - *sample;
    }
    output.write(0, &frame)?;
    let inverted = clock.now().saturating_since(started);
    println!(
        "opened by the worker in {}, and inverted, out and back in, in {}",
        ms(opened),
        ms(inverted)
    );
    Ok(())
}

/// What went wrong with the worker's process or its pipes.
fn failed(why: io::Error) -> Error {
    Error::internal(format!("the worker: {why}"))
}

/// `d` in milliseconds, to a tenth.
fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1e3)
}
