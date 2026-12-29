//! The workflow `flat`: a master flat on an empty, lit view, recorded as the next version of
//! the camera's set; Tetera's, as its P5.04a left it.
//!
//! **The exposure** is the camera's own where the brightest colour is 40 to 80 % of full
//! scale, less the set's dark of that exposure where it has one, and set until it is where
//! not, within the camera's range: refused, saying what to change, where the light can't
//! make it so, or where too much of the field saturates.
//!
//! **Two places.** Its frames are averaged where the slide is, and again with the stage
//! moving the slide by [`SECOND_PLACE_UM`] along x, and back: dust on the slide moves with it
//! and dust on the optics doesn't. Each colour's samples are taken over their mean at each
//! place; where a sample's neighbourhood differs between the two by more than [`MOVED`], the
//! place whose neighbourhood is the brighter gives it, as dust darkens only where it is, and
//! elsewhere their mean does. Refused if the light changed between them, or if more than
//! [`MOVED_MOST`] of the field moved. With no stage, the one place, and said so.
//!
//! **Its dark.** The master is kept as its frames' mean, with its exposure and gain, and the
//! set's dark of those, where it has one, is the flat's. Where it hasn't, the flat applies
//! once a run of `dark` takes one, as P3.09's wizard runs `dark` after it, and as a camera
//! with no light to switch off must be covered first. The flat is not defocused, as Tetera's
//! was: its spec asks the two places alone.

use crate::Isp;
use crate::dark::frames::{self, Borrowed, Colours, Frames, Stack, averaged};
use crate::step::Correction;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tetera_ext_api::core::frame::PixelFormat;
use tetera_ext_api::core::geometry::StagePos;
use tetera_ext_api::core::{Error, ErrorKind, Result, Um};
use tetera_ext_api::hal::camera::{Camera, CameraConfig};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::node::Value;
use tetera_ext_api::ui::panel::{Button, Integer, Number, Toggle};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::workflow::parse;
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor};
use tetera_store::calibration::{Calibrations, MasterFlat, Measurement, Part};

/// The settings' version.
pub const VERSION: u32 = 1;

/// The flat's brightest colour, less its dark, a share of full scale: within it, or the
/// exposure is set first. The brightest, as a lamp's colours differ.
pub const FLAT_LEVEL: (f64, f64) = (0.4, 0.8);

/// The level an exposure set for the flat aims at.
pub const AIM: f64 = 0.6;

/// A sample this near full scale is saturated, a share of it.
pub const SATURATION: f64 = 0.995;

/// The share of a flat's frame's samples that may be saturated.
pub const SATURATED: f64 = 0.001;

/// How far the stage moves the slide for the second place, along x, µm, unless the settings
/// say otherwise.
pub const SECOND_PLACE_UM: f64 = 1_000.0;

/// How much a sample's neighbourhood may differ between the two places, a share of its
/// colour's mean, before it is taken for dust that moved with the slide.
pub const MOVED: f64 = 0.03;

/// A sample's neighbourhood, for [`MOVED`]: the samples of its own colour this many either
/// side, 5 × 5 of them, over which the camera's noise averages away and dust doesn't.
pub const MOVED_SPAN: usize = 2;

/// The share of the field that may move with the slide: more, and the slide is too dirty to
/// flatten with.
pub const MOVED_MOST: f64 = 0.05;

/// How much a colour's level may differ between the two places, a share: more, and the light
/// changed between them.
pub const LIGHT_CHANGED: f64 = 0.05;

/// The cells uniformity is judged over, pixels each way.
pub const CELL: usize = 32;

/// Exposures tried before the level is taken as unsteady.
const TRIES: usize = 12;

/// A level this near full scale says nothing of how far over it the light is, a share.
const NEAR_FULL: f64 = 0.95;

/// How long the stage may take to move the slide and back.
const MOVE_WAIT: Duration = Duration::from_secs(120);

/// What the app says `flat` does.
const BLURB: &str = "Takes a master flat on an empty, lit view, at two places on the slide, \
                     for the live view to divide out: the vignetting and the dust on the \
                     optics.";

/// What a run of `flat` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FlatSettings {
    /// Frames averaged at each place: 16, as Tetera's.
    #[schemars(range(min = 1, max = 256))]
    pub frames: u32,
    /// How far the stage moves the slide for the second place, along x, µm: 0 for one
    /// place.
    #[schemars(range(min = 0.0, max = 50_000.0))]
    pub second_place_um: f64,
    /// Versions of the camera's calibration set kept, its current one among them.
    #[schemars(range(min = 1, max = 100))]
    pub versions_kept: u32,
    /// Take the flat out of the current set, measuring none: its correction turns off.
    pub take_out: bool,
}

impl Default for FlatSettings {
    fn default() -> Self {
        Self {
            frames: 16,
            second_place_um: SECOND_PLACE_UM,
            versions_kept: 10,
            take_out: false,
        }
    }
}

impl FlatSettings {
    /// What is wrong with them, each said: none if they can run.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let most = crate::dark::MOST_FRAMES;
        if !(1..=most).contains(&self.frames) {
            problems.push(format!(
                "a flat averages 1 to {most} frames at each place, not {}",
                self.frames
            ));
        }
        if !(self.second_place_um.is_finite() && (0.0..=50_000.0).contains(&self.second_place_um)) {
            problems.push(format!(
                "the second place is 0 to 50,000 µm along x, not {}",
                self.second_place_um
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
}

/// How even a frame of the empty view is: each colour's worst cell, [`CELL`] pixels square,
/// against that colour's mean over the frame, a share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Uniformity {
    /// A new frame less its dark and divided by the flat, as the live view has it: each
    /// colour's.
    pub corrected: Vec<f64>,
    /// The same frame less its dark alone.
    pub uncorrected: Vec<f64>,
}

/// What a master flat found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FlatReport {
    /// Its frames' exposure, ms, as the camera took it.
    pub exposure_ms: f64,
    /// Their gain.
    pub gain: f64,
    /// Frames averaged at each place.
    pub frames: u32,
    /// Each place's brightest colour's mean, a share of full scale, less the dark where the
    /// set had one of its exposure and gain.
    pub levels: Vec<f64>,
    /// Whether the levels are less a dark.
    pub less_dark: bool,
    /// The share of the field that moved with the slide between the places, left out.
    pub moved: f64,
    /// How even a new frame is with the flat and without: where its dark was taken.
    pub uniformity: Option<Uniformity>,
}

/// What a run of `flat` gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FlatTaken {
    /// The camera's calibration set.
    pub set: u32,
    /// Its new version, now its current.
    pub version: u32,
    /// Whether the flat applies: whether its dark is taken.
    pub applies: bool,
    /// What it found; none where it was taken out.
    pub report: Option<FlatReport>,
}

/// The workflow `flat`, recording into the ISP's sets.
pub(crate) struct FlatWorkflow {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    isp: Arc<Isp>,
}

impl FlatWorkflow {
    /// `flat`, recording into `isp`'s sets.
    pub(crate) fn new(isp: Arc<Isp>) -> Result<Self> {
        let settings = Settings::typed::<FlatSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            super::ID,
            "Flat field",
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

    /// The master, measured and recorded.
    fn take(&self, ctx: &Context, settings: &FlatSettings) -> Result<FlatTaken> {
        let camera = ctx.camera()?.clone();
        let now = frames::now(ctx, &*camera)?;
        let sets = self.isp.calibrations();
        let full = frames::full_scale(camera.config().format)?;
        light_on(ctx)?;
        let set = Darks { sets, now: &now };
        let borrowed = Borrowed::new(camera.clone());
        let (config, first) = expose(ctx, &camera, &borrowed, &set, full)?;
        let (exposure_ms, gain) = (ms(config.exposure), config.frame_gain());
        let dark = set.dark(exposure_ms, gain);
        saturation(&first, full)?;
        let colours = Colours::of(&first)?;
        let n = settings.frames;
        let said = |place: u32| format!("A flat's frames at place {place}");
        let at_one = averaged(ctx, &camera, n, |k| {
            ctx.progress(Progress::new(said(1)).with_items(k, Some(2 * u64::from(n))));
        })?;
        let at_two = match ctx.stage() {
            Ok(stage) if settings.second_place_um > 0.0 => {
                Some(moved(ctx, &**stage, settings.second_place_um, || {
                    averaged(ctx, &camera, n, |k| {
                        let done = u64::from(n) + k;
                        ctx.progress(
                            Progress::new(said(2)).with_items(done, Some(2 * u64::from(n))),
                        );
                    })
                })?)
            }
            Ok(_) => None,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                ctx.warn("the instrument has no stage to move the slide: the flat is of one place, so dust on the slide stays in it");
                None
            }
            Err(e) => return Err(e),
        };
        let offset = dark.as_ref().map(frames::values).transpose()?;
        let less = |stack: &Stack| -> Vec<f64> {
            let means = stack.means();
            match &offset {
                Some(d) => means.iter().zip(d).map(|(v, d)| v - d).collect(),
                None => means,
            }
        };
        let one = less(&at_one);
        let mut levels = vec![brightest(&colours, &one) / full];
        let (combined, moved) = match &at_two {
            Some(two) => {
                let two = less(two);
                levels.push(brightest(&colours, &two) / full);
                combine(&one, &two, &colours)?
            }
            None => (one, 0.0),
        };
        // Kept as its frames' mean: its dark is added back where it was taken out.
        let kept = combined.iter().enumerate().map(|(k, v)| {
            let v = v + offset.as_ref().map_or(0.0, |d| d[k]);
            v.round().clamp(0.0, full) as u32
        });
        let pixels = frames::like(at_one.first(), kept)?;
        // Judged before it is recorded, where its dark is the set's already: a run that
        // fails leaves the set as it was (ADR-0039).
        let uniformity = match &dark {
            Some(dark) => {
                ctx.progress(Progress::new("The flat judged"));
                Some(judged(ctx, &camera, &pixels, dark, config.format)?)
            }
            None => None,
        };
        drop(borrowed);
        let report = FlatReport {
            exposure_ms,
            gain,
            frames: n,
            levels,
            less_dark: offset.is_some(),
            moved,
            uniformity,
        };
        let json = serde_json::to_value(&report).map_err(internal)?;
        let flat = MasterFlat {
            exposure_ms,
            gain,
            pixels,
        };
        let kept = settings.versions_kept as usize;
        let recorded = sets.record(&now.setup, Measurement::Flat(flat, json), kept)?;
        let part = recorded.version.flat.as_ref();
        let applies = part.is_some_and(|f| f.dark.is_some());
        Ok(FlatTaken {
            set: recorded.set,
            version: recorded.version.version,
            applies,
            report: Some(report),
        })
    }
}

impl Workflow for FlatWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<FlatSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: FlatSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let kept = settings.versions_kept as usize;
        let (taken, summary) = if settings.take_out {
            let camera = ctx.camera()?;
            let now = frames::now(ctx, &**camera)?;
            let current = self
                .isp
                .calibrations()
                .take_out(&now.setup, Part::Flat, kept)?;
            let summary = format!(
                "Took the flat out of calibration set {}, as its version {}",
                current.set, current.version.version
            );
            let taken = FlatTaken {
                set: current.set,
                version: current.version.version,
                applies: false,
                report: None,
            };
            (taken, summary)
        } else {
            let taken = self.take(ctx, &settings)?;
            let mut summary = format!(
                "Took a master flat into calibration set {}, as its version {}",
                taken.set, taken.version
            );
            if let Some(report) = taken.report.as_ref().filter(|_| !taken.applies) {
                summary.push_str(&format!(
                    "; it applies once its dark, at {} ms and a gain of {}, is taken: switch the \
                     light off, or cover the camera, and run `dark`",
                    report.exposure_ms, report.gain
                ));
            }
            (taken, summary)
        };
        let output = serde_json::to_value(&taken).map_err(internal)?;
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The settings' panel: the frames, the second place, the versions kept, taking the flat out,
/// and the button that runs it.
fn panel() -> Panel {
    Panel::new(vec![
        Integer::new("frames", "Frames")
            .range(1, i64::from(crate::dark::MOST_FRAMES))
            .into(),
        Number::new("second_place_um", "Second place, µm along x")
            .range(0.0, 50_000.0)
            .into(),
        Integer::new("versions_kept", "Versions kept")
            .range(1, 100)
            .into(),
        Toggle::new("take_out", "Take the flat out").into(),
        Button::new("run", "Take a flat").into(),
    ])
}

/// An error that is a bug's, as a value that won't serialise.
fn internal(e: serde_json::Error) -> Error {
    Error::internal(format!("a flat's report as JSON: {e}"))
}

/// `d` in ms.
fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Refused while the instrument's light is off, every channel of it: a flat needs it on. A
/// light the instrument doesn't drive is judged by the frames alone.
fn light_on(ctx: &Context) -> Result<()> {
    let Ok(light) = ctx.illumination() else {
        return Ok(());
    };
    let channels = light.capabilities().channels;
    for channel in &channels {
        if light.state(&channel.name)?.on {
            return Ok(());
        }
    }
    match channels.is_empty() {
        true => Ok(()),
        false => Err(Error::invalid_argument(
            "the light is off: a flat needs an empty view, lit; switch it on, and take the flat again",
        )),
    }
}

/// The camera's set, for its darks.
struct Darks<'a> {
    sets: &'a Calibrations,
    now: &'a crate::Now,
}

impl Darks<'_> {
    /// The set's master dark of `exposure_ms` and `gain`, if it has one that reads.
    fn dark(&self, exposure_ms: f64, gain: f64) -> Option<Value> {
        let current = self.sets.current(&self.now.setup)?;
        let dark = current.version.dark_for(exposure_ms, gain)?;
        self.sets.master(current.set, &dark.master).ok()
    }
}

/// The brightest colour's mean of `values`.
fn brightest(colours: &Colours, values: &[f64]) -> f64 {
    colours.whole(values).into_iter().fold(0.0, f64::max)
}

/// How lit `frame` is: its brightest colour's mean, less `dark` where there is one of its
/// raster, a share of `full`; with the colour's name.
fn level(frame: &Value, dark: Option<&Value>, full: f64) -> Result<(f64, &'static str)> {
    let colours = Colours::of(frame)?;
    let mut values = frames::values(frame)?;
    if let Some(dark) = dark.filter(|d| d.raster() == frame.raster()) {
        for (v, d) in values.iter_mut().zip(frames::values(dark)?) {
            *v -= d;
        }
    }
    let means = colours.whole(&values);
    let (mut at, mut most) = (0, f64::MIN);
    for (c, m) in means.iter().enumerate() {
        if *m > most {
            (at, most) = (c, *m);
        }
    }
    Ok((most / full, colours.names[at]))
}

/// The camera set to the flat's exposure: its own where the brightest colour is within
/// [`FLAT_LEVEL`], else set toward [`AIM`] within its range, a frame at a time. A sensor is
/// linear below full scale, so once two frames are below [`NEAR_FULL`], the next exposure is
/// on the line through them, which also says where the camera's longest exposure would
/// leave the level; a frame near full scale says nothing of how far over it is, so the next
/// is an eighth of its exposure. Its configuration, and its first frame there. Refused,
/// saying what to change, where the light is too dim for the camera's longest exposure, or
/// too bright at its shortest.
fn expose(
    ctx: &Context,
    camera: &Arc<dyn Camera>,
    borrowed: &Borrowed,
    set: &Darks<'_>,
    full: f64,
) -> Result<(CameraConfig, Value)> {
    let capabilities = camera.capabilities();
    let found = borrowed.found().clone();
    let mode = capabilities.mode(found.mode)?;
    let format = mode
        .format(found.format)
        .ok_or_else(|| Error::internal("the camera's format has no exposures"))?;
    let span = format.exposure_ms.span;
    let (shortest, longest) = (span.min, span.max);
    let mut exposure = found.exposure;
    let gain = found.frame_gain();
    // The last frame below full scale: its exposure, ms, and its level.
    let mut below: Option<(f64, f64)> = None;
    for _ in 0..TRIES {
        ctx.check()?;
        let config = borrowed.set(exposure, gain)?;
        let e = ms(config.exposure);
        ctx.progress(Progress::new(format!("Setting the exposure: {e} ms")));
        let frame = Frames::from_now(ctx, &**camera)?.next()?;
        let dark = set.dark(e, config.frame_gain());
        let (level, colour) = level(&frame, dark.as_ref(), full)?;
        if (FLAT_LEVEL.0..=FLAT_LEVEL.1).contains(&level) {
            return Ok((config, frame));
        }
        let said = |at: String| {
            let less = match dark.is_some() {
                true => ", less its dark,",
                false => "",
            };
            format!(
                "the empty view's brightest colour, {colour}, is at {:.1} % of full scale{less} \
                 {at}: a flat needs {:.0} to {:.0} %",
                100.0 * level,
                100.0 * FLAT_LEVEL.0,
                100.0 * FLAT_LEVEL.1
            )
        };
        let dim = |at: String| {
            Error::invalid_argument(format!(
                "{}; raise the light, or take the slide's specimen out of the view, and take \
                 the flat again",
                said(at)
            ))
        };
        let wanted = match below {
            _ if level >= NEAR_FULL => e / 8.0,
            Some((e0, l0)) if (e - e0).abs() > 1e-9 * e.max(1.0) => {
                let rate = (level - l0) / (e - e0);
                let offset = level - rate * e;
                let at_longest = offset + rate * longest;
                if level < FLAT_LEVEL.0 && at_longest < FLAT_LEVEL.0 {
                    return Err(dim(format!(
                        "at {e} ms, and would be at {:.1} % at the camera's longest exposure, \
                         {longest} ms",
                        100.0 * at_longest.max(0.0)
                    )));
                }
                match rate > 0.0 {
                    true => (AIM - offset) / rate,
                    false => e / 8.0,
                }
            }
            _ => e * AIM / level.max(1e-4),
        };
        if level < NEAR_FULL {
            below = Some((e, level));
        }
        let wanted = wanted.clamp(shortest.max(1e-3), longest);
        let next = format.nearest_exposure(Duration::from_secs_f64(wanted / 1e3));
        if (ms(next) - e).abs() <= 1e-9 * e.max(1.0) {
            return Err(match level < FLAT_LEVEL.0 {
                true => dim(format!("at the camera's longest exposure, {e} ms")),
                false => Error::invalid_argument(format!(
                    "{}; lower the light, and take the flat again",
                    said(format!("at the camera's shortest exposure, {e} ms"))
                )),
            });
        }
        exposure = next;
    }
    Err(Error::invalid_argument(format!(
        "the empty view's level didn't settle within {:.0} to {:.0} % of full scale in {TRIES} \
         exposures: keep the light steady, and take the flat again",
        100.0 * FLAT_LEVEL.0,
        100.0 * FLAT_LEVEL.1
    )))
}

/// Refused if more than [`SATURATED`] of `frame`'s samples are saturated.
fn saturation(frame: &Value, full: f64) -> Result<()> {
    let values = frames::values(frame)?;
    let saturated = values.iter().filter(|v| **v >= SATURATION * full).count();
    let share = saturated as f64 / values.len().max(1) as f64;
    if share > SATURATED {
        return Err(Error::invalid_argument(format!(
            "{:.2} % of the empty view's samples are saturated, and a flat allows {:.1} %: \
             lower the light, or even it, and take the flat again",
            100.0 * share,
            100.0 * SATURATED
        )));
    }
    Ok(())
}

/// `take`'s frames with the stage moving the slide `dx` µm along x, the other way where the
/// stage can't go that way, and back, whatever happens.
fn moved<T>(
    ctx: &Context,
    stage: &dyn Stage,
    dx: f64,
    take: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let here = stage.reading()?.position;
    let to = |dx: f64| StagePos::new(Um(here.x.0 + dx), here.y, here.z);
    stage
        .move_to(to(dx), None)
        .or_else(|_| stage.move_to(to(-dx), None))
        .map_err(|e| e.context("the stage moving the slide for the flat's second place"))?;
    let taken = frames::waited(ctx, stage.wait(MOVE_WAIT, ctx.cancel())).and_then(|_| take());
    let back = stage
        .move_to(here, None)
        .and_then(|()| frames::waited(ctx, stage.wait(MOVE_WAIT, ctx.cancel())));
    let taken = taken?;
    back.map_err(|e| e.context("the stage moving the slide back from the flat's second place"))?;
    Ok(taken)
}

/// The two places' samples as one, Tetera's way: each colour's over its mean at each place;
/// where a sample's neighbourhood agrees within [`MOVED`] between them, their mean, and
/// where not, the sample at the place whose neighbourhood is the brighter; in the first
/// place's counts. With the share of the samples that moved. Refused if a colour has no
/// light, if more than [`MOVED_MOST`] of the field moved, or if the light changed.
pub(crate) fn combine(first: &[f64], second: &[f64], colours: &Colours) -> Result<(Vec<f64>, f64)> {
    let (ones, twos) = (colours.whole(first), colours.whole(second));
    for (c, name) in colours.names.iter().enumerate() {
        if !(ones[c] > 0.0 && twos[c] > 0.0) {
            return Err(Error::invalid_argument(format!(
                "the empty view has no {name} above its dark: a flat needs light in every colour"
            )));
        }
    }
    let over = |values: &[f64], means: &[f64]| -> Vec<f64> {
        (values.iter().zip(&colours.of))
            .map(|(v, c)| v / means[usize::from(*c)])
            .collect()
    };
    let (a, b) = (over(first, &ones), over(second, &twos));
    let (near_a, near_b) = (neighbourhoods(&a, colours), neighbourhoods(&b, colours));
    let mut moved = 0usize;
    let mut out = Vec::with_capacity(a.len());
    for k in 0..a.len() {
        let one = if (near_a[k] - near_b[k]).abs() > MOVED {
            moved += 1;
            if near_a[k] > near_b[k] { a[k] } else { b[k] }
        } else {
            (a[k] + b[k]) / 2.0
        };
        out.push(one * ones[usize::from(colours.of[k])]);
    }
    // Moved first: a specimen in the view changes its colours' means too, and what moved
    // says what to do about it.
    let share = moved as f64 / out.len().max(1) as f64;
    if share > MOVED_MOST {
        return Err(Error::invalid_argument(format!(
            "{:.1} % of the field moved with the slide, and {:.0} % is allowed: take the \
             specimen out of the view, or clean the slide, and take the flat again",
            100.0 * share,
            100.0 * MOVED_MOST
        )));
    }
    for (c, name) in colours.names.iter().enumerate() {
        if (twos[c] - ones[c]).abs() > LIGHT_CHANGED * ones[c] {
            return Err(Error::invalid_argument(format!(
                "the light changed by {:+.1} % in {name} between the flat's two places, and \
                 {:.0} % is allowed: keep it as it is, and take the flat again",
                100.0 * (twos[c] / ones[c] - 1.0),
                100.0 * LIGHT_CHANGED
            )));
        }
    }
    Ok((out, share))
}

/// Each sample's neighbourhood's mean in `values`: the samples of its own colour,
/// [`MOVED_SPAN`] of them either side, fewer at the edges. A mosaic's colours are its four
/// sites of a tile, each every other site; an image's, its channels.
fn neighbourhoods(values: &[f64], colours: &Colours) -> Vec<f64> {
    let (w, h, c) = (colours.width, colours.height, colours.channels);
    let (step, planes): (usize, Vec<(usize, usize, usize)>) = match colours.mosaic {
        true => (2, vec![(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0)]),
        false => (1, (0..c).map(|ch| (0, 0, ch)).collect()),
    };
    let mut out = vec![0.0; values.len()];
    for (ox, oy, ch) in planes {
        let (pw, ph) = (
            w.saturating_sub(ox).div_ceil(step),
            h.saturating_sub(oy).div_ceil(step),
        );
        let at = |px: usize, py: usize| ((py * step + oy) * w + px * step + ox) * c + ch;
        let mut sums = vec![0.0; (pw + 1) * (ph + 1)];
        for py in 0..ph {
            let mut row = 0.0;
            for px in 0..pw {
                row += values[at(px, py)];
                sums[(py + 1) * (pw + 1) + px + 1] = sums[py * (pw + 1) + px + 1] + row;
            }
        }
        for py in 0..ph {
            let (y0, y1) = (py.saturating_sub(MOVED_SPAN), (py + MOVED_SPAN + 1).min(ph));
            for px in 0..pw {
                let (x0, x1) = (px.saturating_sub(MOVED_SPAN), (px + MOVED_SPAN + 1).min(pw));
                let sum =
                    sums[y1 * (pw + 1) + x1] - sums[y0 * (pw + 1) + x1] - sums[y1 * (pw + 1) + x0]
                        + sums[y0 * (pw + 1) + x0];
                out[at(px, py)] = sum / ((y1 - y0) * (x1 - x0)) as f64;
            }
        }
    }
    out
}

/// Each colour's worst [`CELL`]-pixel cell of `values` against its mean over the frame, a
/// share.
pub(crate) fn unevenness(values: &[f64], colours: &Colours) -> Vec<f64> {
    let whole = colours.whole(values);
    let mut worst = vec![0.0f64; whole.len()];
    for cy in 0..colours.height / CELL {
        for cx in 0..colours.width / CELL {
            let cell = colours.means(
                values,
                (cx * CELL, (cx + 1) * CELL),
                (cy * CELL, (cy + 1) * CELL),
            );
            for c in 0..whole.len() {
                worst[c] = worst[c].max((cell[c] / whole[c] - 1.0).abs());
            }
        }
    }
    worst
}

/// How even a new frame of `camera`, as it is set now, in `format`, is with `flat` and
/// without: less `dark` both ways, the flat's dark, as the live view has it.
fn judged(
    ctx: &Context,
    camera: &Arc<dyn Camera>,
    flat: &Value,
    dark: &Value,
    format: PixelFormat,
) -> Result<Uniformity> {
    let gains = super::gains(&crate::dark::subtracted(flat, dark)?)?;
    let fresh = Frames::from_now(ctx, &**camera)?.next()?;
    let less = crate::dark::subtracted(&fresh, dark)?;
    let significant_bits = match format {
        PixelFormat::Mono16 { significant_bits } => Some(significant_bits),
        _ => None,
    };
    let corrected = super::Flat { significant_bits }.cpu(&less, &gains)?;
    let colours = Colours::of(&less)?;
    Ok(Uniformity {
        corrected: unevenness(&frames::values(&corrected)?, &colours),
        uncorrected: unevenness(&frames::values(&less)?, &colours),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::BayerPattern;
    use tetera_ext_api::node::{Channels, Image, Mosaic, Sites};

    /// The colours of a 64 × 64 RGGB mosaic.
    fn colours() -> Colours {
        let sites = Image::new(64, 64, Channels::One, vec![0u16; 64 * 64]).unwrap();
        let mosaic = Mosaic::new(BayerPattern::Rggb, 12, Sites::from(sites)).unwrap();
        Colours::of(&Value::Raw(mosaic)).unwrap()
    }

    #[test]
    fn dust_that_moves_with_the_slide_is_left_out_and_dust_on_the_optics_stays() {
        let colours = colours();
        let even = vec![1000.0; 64 * 64];
        let dust = |values: &mut [f64], x0: usize, y0: usize| {
            for y in y0..y0 + 8 {
                for x in x0..x0 + 8 {
                    values[y * 64 + x] *= 0.8;
                }
            }
        };
        let (mut one, mut two) = (even.clone(), even.clone());
        // On the optics: at both places. On the slide: at one only.
        dust(&mut one, 40, 40);
        dust(&mut two, 40, 40);
        dust(&mut one, 8, 8);
        let (out, moved) = combine(&one, &two, &colours).unwrap();
        assert!(moved > 0.0 && moved < MOVED_MOST, "{moved}");
        let mean = colours.whole(&out)[1];
        assert!(
            (out[10 * 64 + 10] / mean - 1.0).abs() < 0.02,
            "the slide's dust is gone"
        );
        assert!(out[44 * 64 + 44] / mean < 0.85, "the optics' dust stays");
    }

    #[test]
    fn a_light_that_changed_between_the_places_or_a_dirty_slide_is_refused() {
        let colours = colours();
        let one = vec![1000.0; 64 * 64];
        let brighter = vec![1100.0; 64 * 64];
        let refused = combine(&one, &brighter, &colours).unwrap_err();
        assert!(
            refused.message().contains("the light changed by +10.0 %"),
            "{refused}"
        );
        // An eighth of the field dimmed by 15 %: the colours' means by 2 %, under the light's
        // change allowed, and the eighth's neighbourhoods far past it.
        let mut dirty = one.clone();
        for v in &mut dirty[..64 * 8] {
            *v *= 0.85;
        }
        let refused = combine(&dirty, &one, &colours).unwrap_err();
        assert!(
            refused.message().contains("moved with the slide"),
            "{refused}"
        );
    }

    #[test]
    fn a_field_more_than_a_thousandth_saturated_is_refused() {
        let frame = |saturated: usize| {
            let mut sites = vec![2_000u16; 100 * 100];
            for v in &mut sites[..saturated] {
                *v = 4_095;
            }
            let sites = Image::new(100, 100, Channels::One, sites).unwrap();
            Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, Sites::from(sites)).unwrap())
        };
        assert!(saturation(&frame(10), 4_095.0).is_ok(), "a thousandth");
        let refused = saturation(&frame(11), 4_095.0).unwrap_err();
        assert!(
            refused.message().contains("0.11 % of the empty view"),
            "{refused}"
        );
    }

    #[test]
    fn unevenness_is_each_colours_worst_cell_against_its_mean() {
        let colours = colours();
        let mut values = vec![100.0; 64 * 64];
        // The left half's red sites brighter by a tenth: each half a cell.
        for y in (0..64).step_by(2) {
            for x in (0..32).step_by(2) {
                values[y * 64 + x] = 110.0;
            }
        }
        let worst = unevenness(&values, &colours);
        assert!((worst[0] - 5.0 / 105.0).abs() < 1e-9, "{worst:?}");
        assert_eq!((worst[1], worst[2]), (0.0, 0.0));
    }
}
