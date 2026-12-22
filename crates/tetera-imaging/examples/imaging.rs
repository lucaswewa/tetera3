//! The imaging algorithms on the test pattern, at the sim camera's default of 1,600 × 1,200
//! sites of 12 bits: sampled into a mosaic, demosaiced both ways with each one's PSNR,
//! binned and resized to a viewport, measured, stretched and shown. Each step's time is
//! printed, as the system clock tells it.
//!
//! Run it with `cargo run -p tetera-imaging --release --example imaging`; `-- --smoke` runs
//! it at 160 × 120, and `-- --out <folder>` writes each picture to the folder, as PPM or PGM.

use std::path::{Path, PathBuf};
use tetera_core::frame::BayerPattern;
use tetera_core::{Clock, Error, Result, SystemClock};
use tetera_imaging::{
    BinMode, Curve, Demosaic, DisplayTransform, Histograms, Image, Levels, Line, Resize, Stretch,
    bin, bin_factor, demosaic, display, fit, mosaic_profile, pattern, resize, saturation,
};

/// `f`, its time printed after `what`.
fn timed<T>(clock: &SystemClock, what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let start = clock.now();
    let result = f()?;
    let ms = clock.now().saturating_since(start).as_secs_f64() * 1e3;
    println!("{what:<44} {ms:>8.1} ms");
    Ok(result)
}

/// `image`, 8-bit grey or RGB, as a binary PGM or PPM in `folder`.
fn write(folder: Option<&Path>, name: &str, image: &Image<u8>) -> Result<()> {
    let Some(folder) = folder else {
        return Ok(());
    };
    let (magic, extension) = match image.channels() {
        1 => ("P5", "pgm"),
        3 => ("P6", "ppm"),
        c => {
            return Err(Error::invalid_argument(format!(
                "no picture of {c} channels"
            )));
        }
    };
    let mut bytes = format!("{magic}\n{} {}\n255\n", image.width(), image.height()).into_bytes();
    for row in image.rows() {
        bytes.extend_from_slice(row);
    }
    let path = folder.join(format!("{name}.{extension}"));
    std::fs::write(&path, bytes)
        .map_err(|e| Error::internal(format!("writing {}: {e}", path.display())))?;
    println!("  wrote {}", path.display());
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let smoke = args.iter().any(|a| a == "--smoke");
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    if let Some(folder) = &out {
        std::fs::create_dir_all(folder)
            .map_err(|e| Error::internal(format!("making {}: {e}", folder.display())))?;
    }
    let folder = out.as_deref();
    let (width, height) = if smoke { (160, 120) } else { (1_600, 1_200) };
    let viewport = if smoke { (128, 72) } else { (640, 360) };
    let clock = SystemClock::new();
    println!(
        "The test pattern at {width} × {height}, 12 bits, on {} threads:",
        rayon::current_num_threads()
    );

    let rgb = timed(&clock, "the test pattern", || {
        Ok(pattern::test_pattern(width, height, 12))
    })?;
    let raw = timed(&clock, "sampled into an RGGB mosaic", || {
        tetera_imaging::bayer::mosaic(rgb.view(), BayerPattern::Rggb, 12)
    })?;
    let full = raw.layout().max();
    let linear = DisplayTransform::uniform(3, Levels::full(full), Curve::Linear)?;
    write(folder, "pattern", &display(rgb.view(), &linear)?)?;

    for method in Demosaic::ALL {
        let image: Image<u16> = timed(&clock, &format!("demosaiced, {method:?}"), || {
            demosaic(raw.view(), method)
        })?;
        let db = pattern::psnr(rgb.view(), image.view(), full)?;
        println!("  {db:.2} dB against the pattern");
        write(
            folder,
            &format!("{method:?}").to_lowercase(),
            &display(image.view(), &linear)?,
        )?;
    }

    // A preview: binned as far as the viewport allows, demosaiced, resized to fit.
    let size = fit((width, height), viewport, 1.0);
    let factor = bin_factor((width, height), size);
    println!(
        "A preview of {} × {} in a {} × {} viewport, binned by {factor}:",
        size.0, size.1, viewport.0, viewport.1
    );
    let binned = timed(&clock, &format!("binned by {factor}, the mean"), || {
        bin(raw.view(), factor, BinMode::Mean)
    })?;
    let image: Image<u16> = timed(&clock, "demosaiced, MalvarHeCutler", || {
        demosaic(binned.view(), Demosaic::MalvarHeCutler)
    })?;
    let plan = Resize::new(image.width(), image.height(), size.0, size.1)?;
    let small = timed(&clock, "resized to the viewport", || {
        resize(image.view(), &plan)
    })?;
    let histograms = timed(&clock, "its histograms, 256 bins", || {
        Histograms::of_image(small.view(), full, 256)
    })?;
    let transform = Stretch::default().transform(&histograms, Curve::Srgb)?;
    let levels = Stretch::default().levels(&histograms)?;
    println!(
        "  stretched to black {} and white {}",
        levels[0].black, levels[0].white
    );
    let shown = timed(&clock, "shown through sRGB", || {
        display(small.view(), &transform)
    })?;
    write(folder, "preview", &shown)?;

    let measured = timed(&clock, "the raw mosaic's histograms", || {
        Histograms::of_mosaic(raw.view(), 256)
    })?;
    let totals: Vec<u64> = (0..3).map(|c| measured.total(c)).collect();
    println!("  red, green and blue sites: {totals:?}");
    let mask = timed(&clock, "its saturation mask at the preview's size", || {
        saturation(raw.view().sites(), full, size)
    })?;
    println!("  {:.3} % of the sites saturated", 100.0 * mask.share());
    write(folder, "saturation", &mask.mask)?;
    let row = mosaic_profile(raw.view(), Line::Row(height / 2));
    println!(
        "  the middle row's profile: {} tiles across",
        row.values[0].len()
    );
    Ok(())
}
