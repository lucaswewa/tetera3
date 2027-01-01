//! The stitching measured on the CPU (P4.03, ADR-0049 decision 18): the simulator's 4 × 4
//! scan on its defaults, its sites 35 % apart, taken in this process on a clock the example
//! moves; then each step timed on the system's clock: developing the tiles, as a capture's
//! preview is and through a calibration set; registering each pair; the solve; and the blend,
//! a band of 256 rows at a time. It says the share registration takes. Run it by hand:
//!
//! ```text
//! cargo run -p tetera-stitch --example stitch-times
//! ```
//!
//! The workspace builds the stitching, the imaging and every dependency optimised, at level 2,
//! in its dev profile too. Nothing is asserted on the times: the notes keep what it said
//! (P4.03's).

#[path = "../tests/bench/mod.rs"]
mod bench;

use bench::{Bench, Grid, off, scan};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, PointPx, SystemClock};
use tetera_imaging::Image;
use tetera_sim_camera::SimCameraSettings;
use tetera_stitch::develop::Development;
use tetera_stitch::mosaic::{Layout, Mosaic};
use tetera_stitch::placement::{self, Options};
use tetera_stitch::scan::Scan;
use tetera_stitch::solve;

/// How long `f` takes on `clock`, and what it gives.
fn timed<T>(clock: &SystemClock, f: impl FnOnce() -> T) -> (Duration, T) {
    let from = clock.now();
    let given = f();
    (clock.now().saturating_since(from), given)
}

/// `d` in milliseconds.
fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1_000.0
}

fn main() {
    let clock = SystemClock::new();
    let grid = Grid {
        columns: 4,
        rows: 4,
        ..Grid::default()
    };
    println!(
        "The simulator's defaults, a 4 × 4 scan 35 % apart; rayon's pool of {} threads.",
        rayon::current_num_threads()
    );
    let bench = Bench::new(&SimCameraSettings::default());
    let taken = scan(&bench, &grid, None);
    let reader = taken.reader();
    let scan = Scan::read(&*reader).expect("the scan");
    let frames = scan.frames().expect("its frames");
    let n = scan.tiles.len();

    // Developed as a capture's preview is: each tile once.
    let preview = Development::preview();
    let (developing, tiles) = timed(&clock, || {
        (0..n)
            .map(|k| scan.develop(&*reader, &preview, k).expect("a tile"))
            .collect::<Vec<Image<u8>>>()
    });

    // Each pair registered, the tiles already developed.
    let options = Options::default();
    let (registering, shifts) = timed(&clock, || {
        placement::shifts(
            &frames,
            |k| Ok(tiles[k].clone()),
            &options.correlation,
            &Cancel::new(),
        )
        .expect("the shifts")
    });
    let expected: Vec<PointPx> = frames.iter().map(|f| f.expected).collect();
    let (solving, placed) = timed(&clock, || solve::solve(&expected, &shifts, &options.solve));
    let worst = off(&placed.places, &taken.truth)
        .into_iter()
        .fold(0.0, f64::max);

    // Blended, a band of 256 rows at a time, the tiles already developed.
    let layout = Layout::of(&placed, (scan.shape.width, scan.shape.height)).expect("its layout");
    let (w, h) = layout.size;
    let (blending, ()) = timed(&clock, || {
        let mut mosaic = Mosaic::new(layout, |k| Ok(tiles[k].clone()));
        let cancel = Cancel::new();
        for top in (0..h).step_by(256) {
            mosaic
                .band(top..(top + 256).min(h), &cancel)
                .expect("a band");
        }
    });

    // Developed through a set of the camera's own dark and flat, at 5 ms.
    bench.expose(5);
    let (sets, named) = bench.calibrated("measure", 8);
    let calibrated = scan_of(&bench, &grid, named);
    let reader = calibrated.reader();
    let through = Scan::read(&*reader).expect("the scan");
    let development = Development::of(through.calibration, &sets);
    let (corrected, _) = timed(&clock, || {
        (0..n)
            .map(|k| through.develop(&*reader, &development, k).expect("a tile"))
            .collect::<Vec<Image<u8>>>()
    });

    let all = developing + registering + solving + blending;
    let used = (placed.ties.iter())
        .filter(|t| matches!(t.fate, solve::Fate::Used { .. }))
        .count();
    println!("| Step | Time, ms | Each |");
    println!("|---|---|---|");
    println!(
        "| Developing {n} tiles, as a preview | {:.0} | {:.1} a tile |",
        ms(developing),
        ms(developing) / n as f64
    );
    println!(
        "| Developing {n} tiles, through the set | {:.0} | {:.1} a tile |",
        ms(corrected),
        ms(corrected) / n as f64
    );
    println!(
        "| Registering {} pairs | {:.0} | {:.1} a pair |",
        shifts.len(),
        ms(registering),
        ms(registering) / shifts.len() as f64
    );
    println!("| The solve | {:.2} | |", ms(solving));
    println!(
        "| Blending {w} × {h}, by bands of 256 rows | {:.0} | {:.1} a band |",
        ms(blending),
        ms(blending) / f64::from(h.div_ceil(256))
    );
    println!(
        "| All, as a preview | {:.0} | registration {:.0} % of it |",
        ms(all),
        100.0 * registering.as_secs_f64() / all.as_secs_f64()
    );
    println!(
        "{used} of {} pairs used; each tile within {worst:.3} pixel of its truth.",
        placed.ties.len()
    );
}

/// `grid` scanned by `bench` again, naming the set `named`.
fn scan_of(bench: &Bench, grid: &Grid, named: tetera_stitch::scan::Named) -> bench::Taken {
    scan(bench, grid, Some(named))
}
