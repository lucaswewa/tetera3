//! The workflow `colour_matrix`: a 3 × 3 matrix from a colour chart of patches in rows and
//! columns, white-balanced first by the set's white balance, recorded as the next version of
//! the camera's set, its colour part, with the white balance it was fitted on. Tetera's
//! colour routine, its matrix alone: the white balance is `white_balance`'s, and the
//! root-polynomial fit it compared is left out, as the ISP takes a 3 × 3 matrix.
//!
//! **The chart's patches.** It starts with the chart's middle in the view's middle, and moves
//! the stage to each patch by the chart's layout, in µm, rounded to the stage's resolution:
//! patch (i, j) at `((i − (columns − 1)/2) · pitch, (j − (rows − 1)/2) · pitch)` from where it
//! started, so that it needs no mapping of the camera to the stage, as the view's middle is
//! the stage's place. Each patch is measured over a square about the view's middle: of the
//! settings' side in µm, through the objective in place's pixel size, or, where no objective
//! is known to be in place, as on the simulated server, the view's middle quarter across. The
//! stage goes back where it started, whatever happens.
//!
//! **Its colours.** The exposure is set where the chart's brightest grey, its white, is 45 to
//! 80 % of full scale, and each colour's offset taken there from two exposures (as
//! `white_balance` takes it). Each patch's colour is its frames' means less the offsets,
//! gained by the set's white balance, and scaled so that the white's mean is its reference's.
//! The matrix is the least-squares fit of those colours to the patches' references, linear
//! sRGB; its rows sum to about 1, so it keeps the white white.
//!
//! **Judged** by ΔE00 to each patch's reference, with the white balance alone and with the
//! matrix: refused where the matrix leaves the patches further from their references, on
//! average, than its settings allow, as when the chart isn't centred, or isn't the chart its
//! settings describe.

use super::measure::{self, Measuring, Region};
use crate::Isp;
use crate::dark::frames::{self, Borrowed, Colours, averaged};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::geometry::StagePos;
use tetera_ext_api::core::{Error, ErrorKind, Result, Um};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Integer, Number, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};
use tetera_imaging::colour::colorimetry::delta_e00_srgb;
use tetera_imaging::colour::fit::{apply, ccm};
use tetera_imaging::colour::fixed_matrix;
use tetera_store::calibration::{ColourMatrix, Measurement, Part};

/// The settings' version.
pub const VERSION: u32 = 1;

/// The simulator's colour chart's patches' references (P3.08's), each one's red, green and
/// blue, linear sRGB, row by row from the stage's least y, each row from its least x: the
/// chart's references by default, which a real chart's sheet replaces.
pub const CHART: [[f64; 3]; 24] = [
    [0.60, 0.08, 0.06],
    [0.65, 0.55, 0.07],
    [0.08, 0.45, 0.10],
    [0.08, 0.45, 0.55],
    [0.07, 0.10, 0.50],
    [0.55, 0.08, 0.45],
    [0.80, 0.35, 0.30],
    [0.85, 0.78, 0.35],
    [0.35, 0.70, 0.38],
    [0.35, 0.72, 0.78],
    [0.33, 0.38, 0.75],
    [0.78, 0.36, 0.72],
    [0.25, 0.20, 0.45],
    [0.85, 0.45, 0.60],
    [0.35, 0.05, 0.10],
    [0.30, 0.30, 0.08],
    [0.05, 0.25, 0.25],
    [0.25, 0.08, 0.30],
    [0.90, 0.90, 0.90],
    [0.59, 0.59, 0.59],
    [0.36, 0.36, 0.36],
    [0.20, 0.20, 0.20],
    [0.09, 0.09, 0.09],
    [0.03, 0.03, 0.03],
];

/// The patches' mean ΔE00 past which the run is refused, unless the settings say otherwise.
pub const MOST_DELTA_E: f64 = 5.0;

/// How long the stage may take to move to a patch, or back.
const MOVE_WAIT: Duration = Duration::from_secs(120);

/// What the app says `colour_matrix` does.
const BLURB: &str = "Fits a colour matrix to a colour chart's patches, white-balanced first, \
                     the stage moving to each in turn from the chart's middle: so that the \
                     live view shows colours true.";

/// What a run of `colour_matrix` takes: the chart, and how it is measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ColourMatrixSettings {
    /// The chart's patches along the stage's x: 6, as the simulator's chart's.
    #[schemars(range(min = 1, max = 16))]
    pub columns: u32,
    /// Its patches along the stage's y: 4.
    #[schemars(range(min = 1, max = 16))]
    pub rows: u32,
    /// From one patch's middle to the next's, µm: 180.
    #[schemars(range(min = 1.0, max = 50_000.0))]
    pub pitch_um: f64,
    /// Each patch's reference, its red, green and blue, linear sRGB from 0 to 1, row by row
    /// from the stage's least y, each row from its least x: one a patch. Among them a grey,
    /// the same in all three, the brightest of which is the chart's white.
    pub references: Vec<[f64; 3]>,
    /// The side of the square each patch is measured over, about its middle, µm: 80. Where
    /// no objective is known to be in place, the square is the view's middle quarter across.
    #[schemars(range(min = 1.0, max = 10_000.0))]
    pub measured_um: f64,
    /// Frames averaged at each patch: 4.
    #[schemars(range(min = 1, max = 256))]
    pub frames: u32,
    /// The most the patches' mean ΔE00 to their references may be with the matrix: past it,
    /// the run is refused.
    #[schemars(range(min = 0.1, max = 100.0))]
    pub most_delta_e: f64,
    /// Versions of the camera's calibration set kept, its current one among them.
    #[schemars(range(min = 1, max = 100))]
    pub versions_kept: u32,
    /// Take the colour matrix out of the current set, measuring none: its correction turns
    /// off.
    pub take_out: bool,
}

impl Default for ColourMatrixSettings {
    fn default() -> Self {
        Self {
            columns: 6,
            rows: 4,
            pitch_um: 180.0,
            references: CHART.to_vec(),
            measured_um: 80.0,
            frames: 4,
            most_delta_e: MOST_DELTA_E,
            versions_kept: 10,
            take_out: false,
        }
    }
}

impl ColourMatrixSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !((1..=16).contains(&self.columns) && (1..=16).contains(&self.rows)) {
            problems.push(format!(
                "a chart has 1 to 16 columns and rows, not {} and {}",
                self.columns, self.rows
            ));
        }
        let patches = self.columns as usize * self.rows as usize;
        if self.references.len() != patches {
            problems.push(format!(
                "a chart of {} × {} patches has {patches} references, one a patch, not {}",
                self.columns,
                self.rows,
                self.references.len()
            ));
        }
        if patches < 3 {
            problems.push(format!(
                "a colour matrix is fitted to 3 patches at least, not {patches}"
            ));
        }
        let bad = (self.references.iter()).find(|t| !t.iter().all(|v| (0.0..=1.0).contains(v)));
        if let Some(t) = bad {
            problems.push(format!(
                "a reference's red, green and blue are each 0 to 1, not {t:?}"
            ));
        } else if self.white().is_none() {
            problems.push(
                "a chart's references have a grey among them, the same in all three and above \
                 0, to scale the patches by"
                    .to_owned(),
            );
        }
        let ranged = |v: f64, (a, b): (f64, f64)| v.is_finite() && (a..=b).contains(&v);
        if !ranged(self.pitch_um, (1.0, 50_000.0)) {
            problems.push(format!(
                "a chart's patches are 1 to 50,000 µm apart, not {}",
                self.pitch_um
            ));
        }
        if !ranged(self.measured_um, (1.0, 10_000.0)) {
            problems.push(format!(
                "a patch is measured over 1 to 10,000 µm, not {}",
                self.measured_um
            ));
        }
        let most = crate::dark::MOST_FRAMES;
        if !(1..=most).contains(&self.frames) {
            problems.push(format!(
                "a colour matrix averages 1 to {most} frames at each patch, not {}",
                self.frames
            ));
        }
        if !ranged(self.most_delta_e, (0.1, 100.0)) {
            problems.push(format!(
                "the most ΔE00 allowed is 0.1 to 100, not {}",
                self.most_delta_e
            ));
        }
        if !(1..=100).contains(&self.versions_kept) {
            problems.push(format!(
                "a set keeps 1 to 100 versions, not {}",
                self.versions_kept
            ));
        }
        problems
    }

    /// Refused, saying what is wrong, unless they can run.
    pub fn check(&self) -> Result<()> {
        match self.problems().as_slice() {
            [] => Ok(()),
            problems => Err(Error::invalid_argument(problems.join("; "))),
        }
    }

    /// The chart's white: its brightest grey, the patch whose reference is the same in all
    /// three, and largest.
    pub fn white(&self) -> Option<usize> {
        (self.references.iter().enumerate())
            .filter(|(_, t)| t[0] == t[1] && t[1] == t[2] && t[0] > 0.0)
            .max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
            .map(|(k, _)| k)
    }

    /// Patch `k`'s column and row.
    fn place(&self, k: usize) -> (u32, u32) {
        let columns = self.columns as usize;
        ((k % columns) as u32, (k / columns) as u32)
    }

    /// Patch (`i`, `j`)'s middle from the chart's, µm, along the stage's x and y.
    fn offset(&self, (i, j): (u32, u32)) -> (f64, f64) {
        let at = |index: u32, count: u32| {
            (f64::from(index) - (f64::from(count) - 1.0) / 2.0) * self.pitch_um
        };
        (at(i, self.columns), at(j, self.rows))
    }
}

/// The colour error over the chart, ΔE00.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColourError {
    /// The mean over the patches.
    pub mean: f64,
    /// The largest.
    pub max: f64,
}

impl ColourError {
    /// Over `errors`.
    fn of(errors: &[f64]) -> Self {
        Self {
            mean: errors.iter().sum::<f64>() / errors.len().max(1) as f64,
            max: errors.iter().copied().fold(0.0, f64::max),
        }
    }
}

/// A patch of the chart, as measured.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChartPatch {
    /// Its column, from the stage's least x.
    pub column: u32,
    /// Its row, from the stage's least y.
    pub row: u32,
    /// Its colour: each colour's mean less its offset, counts.
    pub colour: [f64; 3],
    /// White-balanced and scaled, the white's mean its reference's.
    pub normalised: [f64; 3],
    /// That through the matrix.
    pub corrected: [f64; 3],
    /// Its reference.
    pub reference: [f64; 3],
    /// ΔE00 from it to its reference with the white balance alone.
    pub delta_e: f64,
    /// With the matrix.
    pub corrected_delta_e: f64,
}

/// What a colour matrix found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColourMatrixReport {
    /// Its frames' exposure, ms, as the camera took it.
    pub exposure_ms: f64,
    /// Their gain.
    pub gain: f64,
    /// Frames averaged at each patch.
    pub frames: u32,
    /// A frame's pixel at the sample, µm, through the objective in place, nominally: none
    /// where no objective is known to be in place.
    pub pixel_um: Option<f64>,
    /// The side of the square measured, in the frame's pixels, or a mosaic's sites.
    pub measured_pixels: u32,
    /// The white's patch, counted row by row.
    pub white: u32,
    /// Each colour's offset, counts, from the white at two exposures.
    pub offsets: [f64; 3],
    /// The white balance the colours were gained by: the set's.
    pub white_balance: [f64; 3],
    /// What the gained colours were scaled by.
    pub scale: f64,
    /// The matrix, row by row: red's, green's and blue's.
    pub matrix: [[f64; 3]; 3],
    /// The error with the white balance alone.
    pub white_balance_error: ColourError,
    /// With the matrix.
    pub matrix_error: ColourError,
    /// Each patch, row by row.
    pub patches: Vec<ChartPatch>,
}

/// What a run of `colour_matrix` gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColourMatrixTaken {
    /// The camera's calibration set.
    pub set: u32,
    /// Its new version, now its current.
    pub version: u32,
    /// The matrix recorded; none where it was taken out.
    pub matrix: Option<[[f64; 3]; 3]>,
    /// What it found; none where it was taken out.
    pub report: Option<ColourMatrixReport>,
}

/// The workflow `colour_matrix`, recording into the ISP's sets.
pub(crate) struct ChartWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    isp: Arc<Isp>,
}

/// What a walk over the chart measured.
struct Walked {
    exposure_ms: f64,
    gain: f64,
    offsets: [f64; 3],
    colours: Vec<[f64; 3]>,
}

impl ChartWorkflow {
    /// `colour_matrix`, recording into `isp`'s sets.
    pub(crate) fn new(isp: Arc<Isp>) -> Result<Self> {
        let settings = Settings::typed::<ColourMatrixSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            super::COLOUR_MATRIX,
            "Colour matrix",
            Category::Calibration,
            settings.schema().clone(),
        )
        .blurb(BLURB)
        .panel(panel());
        Ok(Self {
            descriptor,
            settings,
            isp,
        })
    }

    /// The matrix, measured, fitted and recorded.
    fn take(&self, ctx: &Context, s: &ColourMatrixSettings) -> Result<ColourMatrixTaken> {
        let white = s.white().ok_or_else(|| Error::internal("checked"))?;
        let what = "the colour matrix";
        let camera = ctx.camera()?.clone();
        let config = camera.config();
        measure::colour_camera(&config, what)?;
        let stage = match ctx.stage() {
            Ok(stage) => stage.clone(),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(Error::invalid_argument(
                    "the colour matrix moves the stage to each of the chart's patches, and the \
                     instrument has no stage",
                ));
            }
            Err(e) => return Err(e),
        };
        let now = frames::now(ctx, &*camera)?;
        let sets = self.isp.calibrations();
        let balance = (sets.current(&now.setup))
            .and_then(|current| current.version.white_balance.as_ref().map(|w| w.gains))
            .ok_or_else(|| {
                Error::invalid_argument(
                    "the colour matrix is fitted to white-balanced colours, and the camera's \
                     calibration set has no white balance: take one first, with \
                     `white_balance` on an empty, lit view",
                )
            })?;
        let full = frames::full_scale(config.format)?;
        measure::light_on(ctx, what)?;
        let pixel = pixel_um(ctx, &*camera)?;
        let layout = camera.capabilities().layout(&config)?;
        let smaller = layout.width.min(layout.height) as usize;
        let half = match pixel {
            Some(pixel) => (s.measured_um / 2.0 / pixel).round() as usize,
            None => smaller / 8,
        };
        if half == 0 || 2 * half > smaller {
            let across = pixel.map_or(0.0, |p| smaller as f64 * p);
            return Err(Error::invalid_argument(format!(
                "a patch measured over {} µm, {} of the frame's pixels of {:.3} µm: within the \
                 view, {across:.0} µm across, and a pixel at least",
                s.measured_um,
                2 * half,
                pixel.unwrap_or(0.0)
            )));
        }
        let measuring = Measuring {
            region: Region::Middle { half },
            seen: "the chart's white patch",
            what,
            brighter: "raise the light",
        };
        let start = stage.reading()?.position;
        let resolution = stage.capabilities().resolution.0;
        let to = |k: usize| {
            let (dx, dy) = s.offset(s.place(k));
            let snapped = |v: f64| match resolution > 0.0 {
                true => (v / resolution).round() * resolution,
                false => v,
            };
            StagePos::new(
                Um(snapped(start.x.0 + dx)),
                Um(snapped(start.y.0 + dy)),
                start.z,
            )
        };
        let borrowed = Borrowed::new(camera.clone());
        let walked = (|| -> Result<Walked> {
            go(ctx, &*stage, to(white))?;
            let (config, _) = measure::expose(ctx, &camera, &borrowed, full, &measuring)?;
            let rates = measure::rates(ctx, &camera, &borrowed, &config, s.frames, &measuring)?;
            borrowed.set(config.exposure, config.frame_gain())?;
            let n = s.references.len();
            let mut colours = Vec::with_capacity(n);
            for k in 0..n {
                ctx.check()?;
                let (i, j) = s.place(k);
                let said = format!("The chart's patch at column {i}, row {j}");
                ctx.progress(Progress::new(said).with_items(k as u64, Some(n as u64)));
                go(ctx, &*stage, to(k))?;
                let stack = averaged(ctx, &camera, s.frames, |_| {})?;
                let kinds = Colours::of(stack.first())?;
                let means = measuring.region.means(&kinds, &stack.means());
                colours.push(std::array::from_fn(|c| means[c] - rates.offsets[c]));
            }
            Ok(Walked {
                exposure_ms: measure::ms(config.exposure),
                gain: config.frame_gain(),
                offsets: rates.offsets,
                colours,
            })
        })();
        let back = go(ctx, &*stage, start);
        drop(borrowed);
        let walked = walked?;
        back.map_err(|e| e.context("the stage moving back to the chart's middle"))?;
        let report = fitted(s, white, balance, &walked, pixel, half)?;
        let json = serde_json::to_value(&report).map_err(internal)?;
        let matrix = ColourMatrix {
            matrix: report.matrix,
            white_balance: balance,
        };
        let kept = s.versions_kept as usize;
        let recorded = sets.record(&now.setup, Measurement::ColourMatrix(matrix, json), kept)?;
        Ok(ColourMatrixTaken {
            set: recorded.set,
            version: recorded.version.version,
            matrix: Some(report.matrix),
            report: Some(report),
        })
    }
}

/// The matrix fitted to what `walked` measured, white-balanced by `balance` and scaled by the
/// white, `white`; judged, and refused where it leaves the patches further from their
/// references, on average, than `s` allows.
fn fitted(
    s: &ColourMatrixSettings,
    white: usize,
    balance: [f64; 3],
    walked: &Walked,
    pixel_um: Option<f64>,
    half: usize,
) -> Result<ColourMatrixReport> {
    let gained: Vec<[f64; 3]> = (walked.colours.iter())
        .map(|c| std::array::from_fn(|k| c[k] * balance[k]))
        .collect();
    let mean = |c: &[f64; 3]| c.iter().sum::<f64>() / 3.0;
    let lit = mean(&gained[white]);
    if lit.is_nan() || lit <= 0.0 {
        return Err(Error::invalid_argument(
            "the chart's white patch has no light above the sensor's offset: centre the chart's \
             middle in the view, and take the colour matrix again",
        ));
    }
    let scale = mean(&s.references[white]) / lit;
    let normalised: Vec<[f64; 3]> = gained.iter().map(|c| c.map(|v| v * scale)).collect();
    let unfit = |said: String| {
        Error::invalid_argument(format!(
            "{said}: centre the chart's middle in the view, its first patch towards the \
             stage's least x and y, check its layout and references, and take the colour \
             matrix again"
        ))
    };
    let matrix = ccm(&normalised, &s.references).map_err(|e| {
        unfit(format!(
            "the chart's patches fit no colour matrix, as {}",
            e.message()
        ))
    })?;
    fixed_matrix(&matrix)
        .map_err(|e| unfit(format!("{}, which the ISP can't take", e.message())))?;
    let corrected: Vec<[f64; 3]> = normalised.iter().map(|n| apply(&matrix, *n)).collect();
    let patches: Vec<ChartPatch> = (0..normalised.len())
        .map(|k| {
            let (column, row) = s.place(k);
            let reference = s.references[k];
            ChartPatch {
                column,
                row,
                colour: walked.colours[k],
                normalised: normalised[k],
                corrected: corrected[k],
                reference,
                delta_e: delta_e00_srgb(normalised[k], reference),
                corrected_delta_e: delta_e00_srgb(corrected[k], reference),
            }
        })
        .collect();
    let errors = |f: fn(&ChartPatch) -> f64| {
        let each: Vec<f64> = patches.iter().map(f).collect();
        ColourError::of(&each)
    };
    let white_balance_error = errors(|p| p.delta_e);
    let matrix_error = errors(|p| p.corrected_delta_e);
    if matrix_error.mean.is_nan() || matrix_error.mean > s.most_delta_e {
        return Err(unfit(format!(
            "the chart's patches are {:.1} ΔE00 from their references on average with the \
             fitted matrix, and {} is allowed",
            matrix_error.mean, s.most_delta_e
        )));
    }
    Ok(ColourMatrixReport {
        exposure_ms: walked.exposure_ms,
        gain: walked.gain,
        frames: s.frames,
        pixel_um,
        measured_pixels: 2 * half as u32,
        white: white as u32,
        offsets: walked.offsets,
        white_balance: balance,
        scale,
        matrix,
        white_balance_error,
        matrix_error,
        patches,
    })
}

/// The stage at `to`, and still.
fn go(ctx: &Context, stage: &dyn Stage, to: StagePos) -> Result<()> {
    stage.move_to(to, None)?;
    frames::waited(ctx, stage.wait(MOVE_WAIT, ctx.cancel())).map(drop)
}

/// A pixel of `camera`'s frames at the sample, µm, as it is set, through the objective in
/// place, nominally: its sensor sites' at the sample, times the sites a pixel takes across.
/// None while no objective is known to be in place.
fn pixel_um(ctx: &Context, camera: &dyn Camera) -> Result<Option<f64>> {
    let objective = (ctx.objective().ok())
        .and_then(|turret| turret.reading().ok())
        .and_then(|reading| reading.objective);
    let Some(objective) = objective else {
        return Ok(None);
    };
    let capabilities = camera.capabilities();
    let config = camera.config();
    let region = capabilities.sensor_region(&config)?;
    let layout = capabilities.layout(&config)?;
    let across = f64::from(region.width) / f64::from(layout.width.max(1));
    let pixel = objective.pixel_size.0 * across;
    match pixel.is_finite() && pixel > 0.0 {
        true => Ok(Some(pixel)),
        false => Err(Error::invalid_argument(format!(
            "the objective in place, {}, sees a pixel of {pixel} µm: more than 0",
            objective.name
        ))),
    }
}

impl Workflow for ChartWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<ColourMatrixSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: ColourMatrixSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let kept = settings.versions_kept as usize;
        let (taken, summary) = if settings.take_out {
            let camera = ctx.camera()?;
            let now = frames::now(ctx, &**camera)?;
            let sets = self.isp.calibrations();
            let current = sets.take_out(&now.setup, Part::ColourMatrix, kept)?;
            let summary = format!(
                "Took the colour matrix out of calibration set {}, as its version {}",
                current.set, current.version.version
            );
            let taken = ColourMatrixTaken {
                set: current.set,
                version: current.version.version,
                matrix: None,
                report: None,
            };
            (taken, summary)
        } else {
            let taken = self.take(ctx, &settings)?;
            let error = taken.report.as_ref().map(|r| r.matrix_error);
            let summary = format!(
                "Took a colour matrix into calibration set {}, as its version {}: the chart's \
                 patches {:.2} ΔE00 from their references on average, {:.2} at most",
                taken.set,
                taken.version,
                error.map_or(0.0, |e| e.mean),
                error.map_or(0.0, |e| e.max)
            );
            (taken, summary)
        };
        let output = serde_json::to_value(&taken).map_err(internal)?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The settings' panel: the chart's layout, how it is measured, the versions kept, taking the
/// matrix out, and the button that runs it. Its references are its settings', not the
/// panel's.
fn panel() -> Panel {
    Panel::new(vec![
        Integer::new("columns", "Patches along x")
            .range(1, 16)
            .into(),
        Integer::new("rows", "Patches along y").range(1, 16).into(),
        Number::new("pitch_um", "Patches apart, µm")
            .range(1.0, 50_000.0)
            .into(),
        Number::new("measured_um", "Measured over, µm")
            .range(1.0, 10_000.0)
            .into(),
        Integer::new("frames", "Frames at each patch")
            .range(1, i64::from(crate::dark::MOST_FRAMES))
            .into(),
        Integer::new("versions_kept", "Versions kept")
            .range(1, 100)
            .into(),
        Toggle::new("take_out", "Take the colour matrix out").into(),
        Button::new("run", "Fit the colour matrix").into(),
    ])
}

/// An error that is a bug's, as a value that won't serialise.
fn internal(e: serde_json::Error) -> Error {
    Error::internal(format!("a colour matrix's report as JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera's colours of the chart: each reference through `seen`, less nothing, at
    /// `level` counts for white.
    fn walked(seen: &[[f64; 3]; 3], balance: [f64; 3], level: f64) -> Walked {
        let colours = (CHART.iter())
            .map(|t| apply(seen, *t).map(|v| v * level))
            .map(|c| std::array::from_fn(|k| c[k] / balance[k]))
            .collect();
        Walked {
            exposure_ms: 10.0,
            gain: 1.0,
            offsets: [100.0; 3],
            colours,
        }
    }

    #[test]
    fn the_chart_is_laid_out_about_its_middle_row_by_row() {
        let s = ColourMatrixSettings::default();
        assert!(s.check().is_ok());
        assert_eq!(s.white(), Some(18), "the 0.90 grey");
        assert_eq!(s.place(18), (0, 3));
        assert_eq!(s.offset((0, 0)), (-450.0, -270.0));
        assert_eq!(s.offset(s.place(18)), (-450.0, 270.0));
        assert_eq!(s.offset((5, 3)), (450.0, 270.0));
    }

    #[test]
    fn a_crosstalk_is_taken_out_to_its_references() {
        // The simulator's colour camera's crosstalk, whose rows sum to 1, white-balanced.
        let crosstalk = [[0.82, 0.15, 0.03], [0.08, 0.84, 0.08], [0.03, 0.17, 0.80]];
        let balance = [1.1, 1.0, 2.1];
        let walked = walked(&crosstalk, balance, 2_000.0);
        let s = ColourMatrixSettings::default();
        let report = fitted(&s, 18, balance, &walked, Some(0.24), 167).unwrap();
        assert!(report.matrix_error.max < 0.01, "{:?}", report.matrix_error);
        assert!(report.white_balance_error.max > 3.0, "the crosstalk shows");
        for row in report.matrix {
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-6, "keeps white");
        }
        let white = report.patches[18];
        assert!((white.normalised[1] - 0.9).abs() < 1e-9, "{white:?}");
        assert_eq!(report.measured_pixels, 334);
    }

    #[test]
    fn a_chart_that_isnt_its_references_is_refused() {
        let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let s = ColourMatrixSettings::default();
        // The chart turned half round: its patches in the other order.
        let mut turned = walked(&none, [1.0; 3], 2e3);
        turned.colours.reverse();
        let refused = fitted(&s, 18, [1.0; 3], &turned, None, 167).unwrap_err();
        assert!(
            refused
                .message()
                .contains("from their references on average"),
            "{refused}"
        );
        // Every patch the white: the chart's middle off the chart, on glass.
        let mut glass = walked(&none, [1.0; 3], 2e3);
        let white = glass.colours[18];
        glass.colours.iter_mut().for_each(|c| *c = white);
        let refused = fitted(&s, 18, [1.0; 3], &glass, None, 167).unwrap_err();
        assert!(
            refused.message().contains("fit no colour matrix"),
            "{refused}"
        );
        glass.colours.iter_mut().for_each(|c| *c = [0.0; 3]);
        let refused = fitted(&s, 18, [1.0; 3], &glass, None, 167).unwrap_err();
        assert!(refused.message().contains("no light"), "{refused}");
    }

    #[test]
    fn settings_that_describe_no_chart_are_refused_each_said() {
        let wrong = ColourMatrixSettings {
            columns: 5,
            references: vec![[0.5, 0.2, 0.1]; 24],
            ..ColourMatrixSettings::default()
        };
        let problems = wrong.problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("has 20 references"), "{problems:?}");
        assert!(problems[1].contains("a grey among them"), "{problems:?}");
        let wrong = ColourMatrixSettings {
            references: vec![[1.5, 0.2, 0.1]; 24],
            ..ColourMatrixSettings::default()
        };
        assert!(wrong.problems()[0].contains("each 0 to 1"));
    }
}
