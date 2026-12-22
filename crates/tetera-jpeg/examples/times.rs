//! Times JPEG encoding on this machine: a 1920 × 1280 view, as the live stream sends it
//! (P1.14's JPEG node, P1.23's `mjpeg_stream`), and a full frame of the MIChrome 20,
//! 5,472 × 3,648, as a capture's preview is (P1.24). Each is encoded at the default
//! options, quality 80 in 4:2:0, and at a few others, through the thread's own compressor;
//! then the view on several threads at once, a compressor each. It prints Markdown tables,
//! for the notes.
//!
//! The image is a stand-in for a stained specimen: a light background, pink fibres, purple
//! nuclei with soft edges, and a little noise, the same every run.
//!
//! Run it with `cargo run --release -p tetera-jpeg --example times`. `-- --runs N` encodes
//! each image N times after its first, 20 by default, and shows the best and the median;
//! `-- --smoke` encodes small images once, to check that it runs.

use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tetera_core::{Clock, Error, Result, SystemClock};
use tetera_jpeg::{Options, Pixels, Subsampling};

/// The live stream's view.
const VIEW: (u32, u32) = (1920, 1280);
/// The MIChrome 20's full frame.
const FULL: (u32, u32) = (5472, 3648);

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let smoke = args.iter().any(|a| a == "--smoke");
    let runs = match args.iter().position(|a| a == "--runs") {
        Some(i) => args
            .get(i + 1)
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .ok_or_else(|| Error::invalid_argument("--runs takes a number above 0"))?,
        None if smoke => 1,
        None => 20,
    };
    let (view, full) = if smoke {
        ((192, 128), (547, 364))
    } else {
        (VIEW, FULL)
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let threads = thread::available_parallelism().map_or(4, |n| n.get());
    println!(
        "JPEG encoding through libjpeg-turbo, {} build, the best and the median of {runs}, \
         on {threads} hardware threads:\n",
        if cfg!(debug_assertions) {
            "a debug"
        } else {
            "a release"
        },
    );
    println!("| Image | Quality, subsampling | First | Best | Median | Size | PSNR |");
    println!("|---|---|---|---|---|---|---|");
    let options = [
        Options::default(),
        Options::new(80, Subsampling::S444)?,
        Options::new(80, Subsampling::Grey)?,
        Options::new(95, Subsampling::S420)?,
    ];
    for (name, (width, height)) in [("view", view), ("full frame", full)] {
        let samples = specimen(width, height);
        let image = Pixels::rgb(&samples, width, height, width as usize * 3)?;
        for options in options {
            let row = time(&clock, image, options, runs)?;
            println!(
                "| {name}, {width} × {height} | {}, {} | {} | {} | {} | {} KiB | {:.1} dB |",
                options.quality,
                options.subsampling,
                ms(row.first),
                ms(row.best),
                ms(row.median),
                row.bytes.div_ceil(1024),
                row.psnr
            );
        }
    }

    let (width, height) = view;
    let samples = specimen(width, height);
    let image = Pixels::rgb(&samples, width, height, width as usize * 3)?;
    println!("\n| Threads at once | Views encoded | In all | Views a second |");
    println!("|---|---|---|---|");
    let mut counts = vec![1, 2, 4, threads];
    counts.sort_unstable();
    counts.dedup();
    for count in counts {
        let started = clock.now();
        thread::scope(|s| -> Result<()> {
            let workers: Vec<_> = (0..count)
                .map(|_| {
                    s.spawn(|| {
                        for _ in 0..runs {
                            tetera_jpeg::encode(image, Options::default())?;
                        }
                        Ok::<(), Error>(())
                    })
                })
                .collect();
            for worker in workers {
                worker
                    .join()
                    .map_err(|_| Error::internal("an encoding thread panicked"))??;
            }
            Ok(())
        })?;
        let took = clock.now().saturating_since(started);
        let views = count * runs;
        println!(
            "| {count} | {views} | {} | {:.0} |",
            ms(took),
            views as f64 / took.as_secs_f64()
        );
    }
    if smoke {
        println!("\nsmoke: ok");
    }
    Ok(())
}

/// One image's times at one set of options.
struct Times {
    /// The first image on a new thread, which makes its compressor.
    first: Duration,
    best: Duration,
    median: Duration,
    bytes: usize,
    psnr: f64,
}

fn time(clock: &Arc<dyn Clock>, image: Pixels<'_>, options: Options, runs: usize) -> Result<Times> {
    thread::scope(|s| {
        s.spawn(|| -> Result<Times> {
            let mut took = Vec::with_capacity(runs);
            let mut jpeg = Vec::new();
            let mut first = Duration::ZERO;
            for run in 0..=runs {
                let started = clock.now();
                jpeg = tetera_jpeg::encode(image, options)?;
                let elapsed = clock.now().saturating_since(started);
                match run {
                    0 => first = elapsed,
                    _ => took.push(elapsed),
                }
            }
            took.sort();
            let most = image.width() as usize * image.height() as usize * 3;
            let back = tetera_jpeg::decode(&jpeg, most)?;
            // A grey JPEG is measured against the image's brightness, which is all it keeps.
            let psnr = match back.colour() {
                tetera_jpeg::Colour::Rgb => tetera_jpeg::psnr(image, back.pixels())?,
                tetera_jpeg::Colour::Grey => {
                    let luma = brightness(image);
                    let reference =
                        Pixels::grey(&luma, image.width(), image.height(), image.width() as usize)?;
                    tetera_jpeg::psnr(reference, back.pixels())?
                }
            };
            Ok(Times {
                first,
                best: took[0],
                median: took[took.len() / 2],
                bytes: jpeg.len(),
                psnr,
            })
        })
        .join()
        .map_err(|_| Error::internal("the timing thread panicked"))?
    })
}

/// Each pixel's brightness, as JPEG's YCbCr has it (Rec. 601).
fn brightness(image: Pixels<'_>) -> Vec<u8> {
    image
        .rows()
        .flat_map(|row| row.as_chunks::<3>().0)
        .map(|&[r, g, b]| {
            let y = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            y.round() as u8
        })
        .collect()
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1e3)
}

/// A stand-in for a stained specimen, `width × height` of RGB, packed.
fn specimen(width: u32, height: u32) -> Vec<u8> {
    /// Nuclei sit one in each cell of this many pixels, somewhere in it.
    const CELL: i64 = 48;
    const GROUND: [f64; 3] = [236.0, 226.0, 232.0];
    const FIBRE: [f64; 3] = [214.0, 142.0, 186.0];
    const NUCLEUS: [f64; 3] = [96.0, 60.0, 142.0];
    let (cx, cy) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let corner = cx.hypot(cy);
    let mut samples = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (f64::from(x), f64::from(y));
            // Fibres: two waves, each bent by the other.
            let wave = (0.05 * fx + 0.6 * (0.013 * fy).sin()).sin()
                * (0.031 * fy + 0.4 * (0.017 * fx).sin()).sin();
            let fibrous = ((0.5 + 0.5 * wave) * 1.4 - 0.2).clamp(0.0, 1.0) * 0.7;
            // The nearest nucleus, of this cell and its neighbours.
            let (gx, gy) = (i64::from(x) / CELL, i64::from(y) / CELL);
            let mut inked: f64 = 0.0;
            for ny in gy - 1..=gy + 1 {
                for nx in gx - 1..=gx + 1 {
                    let h = hash(nx as u32, ny as u32, 7);
                    let px = (nx * CELL) as f64 + f64::from(h % CELL as u32);
                    let py = (ny * CELL) as f64 + f64::from((h >> 8) % CELL as u32);
                    let radius = 6.0 + f64::from((h >> 16) % 9);
                    let inside = (radius - (fx - px).hypot(fy - py)) / 2.0;
                    inked = inked.max(inside.clamp(0.0, 1.0));
                }
            }
            // A little darker towards the corners, as under a microscope's lamp.
            let lit = 1.0 - 0.12 * ((fx - cx).hypot(fy - cy) / corner).powi(2);
            let colours = GROUND.into_iter().zip(FIBRE).zip(NUCLEUS);
            for (c, ((ground, fibre), nucleus)) in colours.enumerate() {
                let tissue = ground + (fibre - ground) * fibrous;
                let value = (tissue + (nucleus - tissue) * inked) * lit;
                let noise = f64::from(hash(x, y, c as u32) % 7) - 3.0;
                samples.push((value + noise).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    samples
}

fn hash(x: u32, y: u32, c: u32) -> u32 {
    let mut h = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(c.wrapping_mul(0xC2B2_AE3D));
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h
}
