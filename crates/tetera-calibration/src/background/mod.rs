//! The background's record, and the test of a field against it (P3.04, ADR-0043): the
//! empty view's colour statistics, kept as `calibration.background`, and whether a field
//! shows a sample, which M4's scans run on each field.
//!
//! - **The background** is measured from one raw frame of the empty view, by the workflow
//!   `background_detection`, with [`Background::measure`].
//! - **A field is read as the background was** (ADR-0043, 16): binned by a whole number of
//!   pixels each way to about [`ACROSS`] across, two at least on a Bayer mosaic; each
//!   channel divided by the background's white, the empty view's own mean; and converted
//!   linearly, as raw counts are linear in the light, to CIE 1976 L\*u\*v\*: XYZ by sRGB's
//!   matrix, then L\*u\*v\* against D65's white. So bare glass is grey, at u\* and v\* near 0,
//!   wherever the vignetting darkens it.
//! - **Two detectors,** [`Detector`], ported from microscope's P27: by each pixel's colour,
//!   and by each cell's texture, the default.
//! - **The test is pure:** [`Background::test`] gives a [`Verdict`] from a frame and the
//!   record, nothing read or written, so that a scan runs it on each field.
//! - **[`current`]** gives the record measured with the instrument as it is set now: one
//!   measured with another setup is stale, and taken as missing.
//!
//! ```
//! use tetera_calibration::background::{Detection, Detector};
//!
//! // What a field must pass to hold a sample, unless a scan says otherwise.
//! let detection = Detection::default();
//! assert_eq!(detection.detector, Detector::Texture);
//! assert_eq!((detection.tolerance, detection.coverage), (7.0, 25.0));
//! assert!(detection.holds_sample(25.5) && !detection.holds_sample(25.0));
//! ```

mod field;
mod luv;
mod statistics;

use crate::{Record, Setup};
use serde::{Deserialize, Serialize};
use statistics::Image;
use std::fmt;
use tetera_core::{Error, PixelFormat, PixelView, Result, UtcTime};
use tetera_ui_api::SettingsStore;

pub use statistics::{DEVIATION_FLOOR, GRID};

/// The width a frame is binned to, at least, where it is wider (ADR-0043, 16).
pub const ACROSS: u32 = field::ACROSS;

/// The share of a background's samples that may be at full scale: with more, it clips.
pub const CLIPPED: f64 = 0.001;

/// The least share of full scale the brightest colour's mean may be: below it, the view
/// is too dark to measure.
pub const DARKEST: f64 = 0.1;

/// The fewest binned pixels across and down a background is measured over: four to a
/// cell's side.
pub const SMALLEST: usize = 4 * GRID;

/// The colours' names, by channel.
const COLOURS: [&str; 3] = ["red", "green", "blue"];

/// Whether a camera whose frames are in `format` is monochrome: they are grey, neither a
/// Bayer mosaic nor RGB. Its background varies in L\* alone, and a white balance isn't its.
pub fn is_monochrome(format: PixelFormat) -> bool {
    field::is_monochrome(format)
}

/// Each channel's mean and standard deviation, in L\*, u\* and v\*.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Statistics {
    /// The means of L\*, u\* and v\*.
    pub means: [f64; 3],
    /// Their standard deviations.
    pub deviations: [f64; 3],
}

/// How a field is compared with the background (ADR-0043, 17).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Detector {
    /// By each pixel's colour: a pixel is background while its u\* and its v\* are within
    /// the tolerance's number of the background's deviations of its means. The coverage is
    /// the share of pixels that aren't. A tinted background is taken for sample, and a
    /// grey camera has no colour to compare.
    Colour,
    /// By each cell's texture, the default: a cell of the [`GRID`] × [`GRID`] grid holds
    /// sample if any channel's deviation is more than the tolerance times the
    /// background's median cell's. The coverage is the share of cells that do.
    #[default]
    Texture,
}

impl Detector {
    /// Its name, as it serialises: `colour` or `texture`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Colour => "colour",
            Self::Texture => "texture",
        }
    }
}

impl fmt::Display for Detector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

/// What a field must pass to hold a sample (ADR-0043, 18): the detector, its tolerance,
/// and the coverage, in percent, a sample covers more of the field than.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detection {
    /// How the field is compared with the background.
    pub detector: Detector,
    /// How far from the background a pixel's colour, or a cell's texture, is sample: in
    /// the background's deviations for the colour, as a factor of its median's for the
    /// texture. More than 0.
    pub tolerance: f64,
    /// The percentage of the field a sample covers more of: 0 to 100.
    pub coverage: f64,
}

impl Default for Detection {
    /// By texture, at a tolerance of 7, a sample covering more than 25 %: microscope's.
    fn default() -> Self {
        Self {
            detector: Detector::Texture,
            tolerance: 7.0,
            coverage: 25.0,
        }
    }
}

impl Detection {
    /// Every problem with it, each as `<setting>: <why>`: a tolerance that isn't more than
    /// 0, and a coverage outside 0 to 100.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !(self.tolerance.is_finite() && self.tolerance > 0.0) {
            out.push(format!("tolerance: more than 0, not {}", self.tolerance));
        }
        if !(0.0..=100.0).contains(&self.coverage) {
            out.push(format!("coverage: 0 to 100 %, not {}", self.coverage));
        }
        out
    }

    /// Whether a field whose detector found `coverage` percent of it sample holds a
    /// sample: if that is more than its own coverage.
    pub fn holds_sample(&self, coverage: f64) -> bool {
        coverage > self.coverage
    }

    /// Itself, if a background of a camera that is `monochrome` can be tested with it:
    /// [`ErrorKind::InvalidArgument`] for a problem, or for the colour detector on a grey
    /// camera.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
    pub fn check(&self, monochrome: bool) -> Result<()> {
        let problems = self.problems();
        if !problems.is_empty() {
            return Err(Error::invalid_argument(problems.join("; ")));
        }
        if monochrome && self.detector == Detector::Colour {
            return Err(Error::invalid_argument(
                "a monochrome camera sees no colour: detect the sample by its texture",
            ));
        }
        Ok(())
    }
}

/// Whether a field holds a sample, and by how much, as [`Background::test`] found it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// Whether it holds a sample: if `coverage` is more than the detection's.
    pub sample: bool,
    /// The percentage of the field the detector found sample in, 0 to 100.
    pub coverage: f64,
    /// What the field was tested with.
    pub detection: Detection,
}

impl fmt::Display for Verdict {
    /// `sample: 43 % of the field by its texture, more than 25 %`, or `background: …`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, than) = match self.sample {
            true => ("sample", "more than"),
            false => ("background", "no more than"),
        };
        write!(
            f,
            "{what}: {:.0} % of the field by its {}, {than} {} %",
            self.coverage, self.detection.detector, self.detection.coverage
        )
    }
}

/// The background (ADR-0043, 14): the empty view, as a field is read, and what it was
/// measured with. Kept as `calibration.background`, version 1.
///
/// Its JSON, as the app reads it through the `settings` Thing:
///
/// - `setup`: the camera and objective it was measured with ([`Setup`]);
/// - `made`: when, in UTC, as RFC 3339;
/// - `binning`: the frame's pixels to a binned pixel's side, and `width` and `height`,
///   the binned size;
/// - `monochrome`: whether the camera is grey, so its u\* and v\* are 0;
/// - `white`: each colour's mean, red, green and blue, in the camera's counts, which a
///   field's are divided by;
/// - `field`: L\*, u\* and v\*'s means and deviations over the field, each deviation at
///   least [`DEVIATION_FLOOR`];
/// - `cells`: the same for each cell of the [`GRID`] × [`GRID`] grid, by rows, as measured;
/// - `texture`: the cells' median deviations, each at least [`DEVIATION_FLOOR`];
/// - `detection`: what the run was set to test fields with ([`Detection`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Background {
    /// What it was measured with.
    pub setup: Setup,
    /// When it was measured.
    pub made: UtcTime,
    /// The frame's pixels to a binned pixel's side.
    pub binning: u32,
    /// Binned pixels across.
    pub width: u32,
    /// Binned pixels down.
    pub height: u32,
    /// Whether the camera is grey: neither a Bayer mosaic nor RGB.
    pub monochrome: bool,
    /// Each colour's mean, red, green and blue, in the camera's counts.
    pub white: [f64; 3],
    /// L\*, u\* and v\* over the field, each deviation at least [`DEVIATION_FLOOR`].
    pub field: Statistics,
    /// L\*, u\* and v\* in each cell of the grid, by rows.
    pub cells: Vec<Statistics>,
    /// The cells' median deviations, each at least [`DEVIATION_FLOOR`].
    pub texture: [f64; 3],
    /// What its run was set to test fields with.
    pub detection: Detection,
}

impl Record for Background {
    const OWNER: &'static str = "calibration.background";
    const VERSION: u32 = 1;
}

impl Background {
    /// The background `frame` shows, the empty view, measured with `setup`, at `made`, to
    /// be tested with `detection`.
    ///
    /// Refused as [`ErrorKind::InvalidArgument`], saying what to do: a frame of another
    /// format or size than `setup`'s, or one smaller than [`SMALLEST`] binned pixels a
    /// side; a detection that can't test it; a view too dark, its brightest colour's mean
    /// under [`DARKEST`] of full scale, or with none of a colour; one that clips, more
    /// than [`CLIPPED`] of its samples at full scale; and one in which a channel doesn't
    /// vary.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
    pub fn measure(
        frame: &dyn PixelView,
        setup: Setup,
        made: UtcTime,
        detection: Detection,
    ) -> Result<Background> {
        fits(&setup, frame)?;
        let format = frame.layout().format;
        let monochrome = field::is_monochrome(format);
        detection.check(monochrome)?;
        let binning = field::binning(format, frame.layout().width)?;
        let binned = field::read(frame, binning)?;
        if binned.width < SMALLEST || binned.height < SMALLEST {
            return Err(Error::invalid_argument(format!(
                "a background is measured over {SMALLEST} × {SMALLEST} binned pixels at \
                 least, not {} × {}: read more of the camera's sensor",
                binned.width, binned.height
            )));
        }
        let (white, _) = statistics::statistics(&binned.values);
        dark_or_clipped(&binned, white, monochrome)?;
        let image = Image::of(&binned, white, monochrome);
        let (means, deviations) = statistics::statistics(&image.values);
        let deviations = statistics::floor(deviations, monochrome).ok_or_else(blank)?;
        let cells = statistics::cells(&image);
        let spreads: Vec<[f64; 3]> = cells.iter().map(|c| c.1).collect();
        let texture =
            statistics::floor(statistics::medians(&spreads), monochrome).ok_or_else(blank)?;
        Ok(Background {
            setup,
            made,
            binning,
            width: binned.width as u32,
            height: binned.height as u32,
            monochrome,
            white,
            field: Statistics { means, deviations },
            cells: (cells.into_iter())
                .map(|(means, deviations)| Statistics { means, deviations })
                .collect(),
            texture,
            detection,
        })
    }

    /// Whether `frame`, a field, holds a sample, as `detection` tests it against this
    /// background. Pure: nothing is read or written but the frame and the record.
    ///
    /// Refused as [`ErrorKind::InvalidArgument`]: a frame of another format or size than
    /// the background's setup, as its binning and white wouldn't fit; and a detection
    /// that can't test it, as the colour detector on a grey camera. A dark field, or one
    /// that clips, is tested as it is: a dense sample darkens a field.
    ///
    /// [`ErrorKind::InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
    pub fn test(&self, frame: &dyn PixelView, detection: &Detection) -> Result<Verdict> {
        fits(&self.setup, frame)?;
        detection.check(self.monochrome)?;
        let binned = field::read(frame, self.binning)?;
        let image = Image::of(&binned, self.white, self.monochrome);
        let coverage = match detection.detector {
            Detector::Colour => statistics::colour_coverage(
                &image,
                self.field.means,
                self.field.deviations,
                detection.tolerance,
            ),
            Detector::Texture => {
                statistics::texture_coverage(&image, self.texture, detection.tolerance)
            }
        };
        Ok(Verdict {
            sample: detection.holds_sample(coverage),
            coverage,
            detection: *detection,
        })
    }
}

/// The background kept in `store` that was measured with the instrument set up as `now`:
/// `None` if none is kept, or the one kept is stale ([`Setup::is_stale`]), of another
/// version, or doesn't read.
pub fn current(store: &dyn SettingsStore, now: &Setup) -> Result<Option<Background>> {
    Ok(crate::load::<Background>(store)?.filter(|kept| !kept.setup.is_stale(now)))
}

/// Whether `frame` is of `setup`'s format and size.
fn fits(setup: &Setup, frame: &dyn PixelView) -> Result<()> {
    let layout = frame.layout();
    if (layout.format, layout.width, layout.height) == (setup.format, setup.width, setup.height) {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "the frame is {} × {} in {:?}, and the background is of {} × {} in {:?}: measure the \
         background again with the camera as it is set",
        layout.width, layout.height, layout.format, setup.width, setup.height, setup.format
    )))
}

/// Refuses a view too dark to measure, or one that clips.
fn dark_or_clipped(binned: &field::Binned, white: [f64; 3], monochrome: bool) -> Result<()> {
    let colours = if monochrome { 1 } else { 3 };
    let brightest = white[..colours].iter().copied().fold(0.0, f64::max);
    let share = |counts: f64| 100.0 * counts / binned.full_scale;
    if brightest < DARKEST * binned.full_scale {
        return Err(Error::invalid_argument(format!(
            "the view is too dark to measure: its brightest colour averages {:.1} % of full \
             scale, under {:.0} %: turn the light on, or set the camera's exposure first",
            share(brightest),
            100.0 * DARKEST
        )));
    }
    if let Some(c) = (0..colours).find(|&c| white[c] <= 0.0) {
        return Err(Error::invalid_argument(format!(
            "the view has no {} in it: light it with white light",
            COLOURS[c]
        )));
    }
    let clipped = binned.clipped as f64 / binned.samples.max(1) as f64;
    if clipped > CLIPPED {
        return Err(Error::invalid_argument(format!(
            "the view clips: {:.1} % of it is at full scale: shorten the exposure, or set \
             the camera's exposure first",
            100.0 * clipped
        )));
    }
    Ok(())
}

fn blank() -> Error {
    Error::invalid_argument(
        "the view doesn't vary in one of its channels: check the camera is running and the \
         light is on",
    )
}

#[cfg(test)]
mod tests;
