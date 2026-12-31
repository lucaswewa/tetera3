//! The workflow `flat`: a master flat on an empty, lit view, recorded as the next version of
//! the camera's set; Tetera's, as its P5.04a left it, at three places where it had two
//! (P3.14).
//!
//! **The exposure** is the camera's own where the brightest colour is 40 to 80 % of full
//! scale, less the set's dark of that exposure where it has one, and set until it is where
//! not, within the camera's range: refused, saying what to change, where the light can't
//! make it so, or where too much of the field saturates.
//!
//! **Three places.** Its frames are averaged where the slide is, again with the stage moving
//! the slide by [`SECOND_PLACE_UM`] along x, and again by [`THIRD_PLACE_UM`] along y, each
//! from the first and back: dust on the slide moves with it and dust on the optics doesn't.
//! Each colour's samples are taken over their mean at each place, and each sample's
//! neighbourhood is compared: the places whose neighbourhoods are within [`MOVED`] of the
//! brightest's give the sample their mean, as dust darkens only where it is. So where every
//! place agrees, all of them do; where a speck of the slide shades one place, or two, the
//! others; and a speck stays only where every place has one, as the optics' dust does.
//! Refused if more than [`MOVED_MOST`] of the field moved, then if the light changed between
//! any two places. A place's distance of 0 leaves it out; with no stage, the one place, and
//! said so.
//!
//! **Its dark.** The master is kept as its frames' mean, with its exposure and gain, and the
//! set's dark of those, where it has one, is the flat's. Where it hasn't, the flat applies
//! once a run of `dark` takes one, as P3.09's wizard runs `dark` after it, and as a camera
//! with no light to switch off must be covered first. The flat is not defocused, as Tetera's
//! was: its spec asks the places alone.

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
use tetera_ext_api::hal::stage::{Axis, Stage};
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

/// How far the stage moves the slide for the third place, along y, µm, unless the settings
/// say otherwise: as far as for the second, along the other axis.
pub const THIRD_PLACE_UM: f64 = 1_000.0;

/// How much darker a sample's neighbourhood may be at a place than at the brightest place, a
/// share of its colour's mean, before it is taken for dust that moved with the slide.
pub const MOVED: f64 = 0.03;

/// A sample's neighbourhood, for [`MOVED`]: the samples of its own colour this many either
/// side, 5 × 5 of them, over which the camera's noise averages away and dust doesn't.
pub const MOVED_SPAN: usize = 2;

/// The share of the field that may move with the slide: more, and the slide is too dirty to
/// flatten with.
pub const MOVED_MOST: f64 = 0.05;

/// How much a colour's level may differ between any two places, a share: more, and the light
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
const BLURB: &str = "Takes a master flat on an empty, lit view, at three places on the slide, \
                     for the live view to divide out: the vignetting and the dust on the \
                     optics.";

/// What a run of `flat` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FlatSettings {
    /// Frames averaged at each place: 16, as Tetera's.
    #[schemars(range(min = 1, max = 256))]
    pub frames: u32,
    /// How far the stage moves the slide for the second place, along x, µm: 0 for none, and
    /// one place with the third's 0 too.
    #[schemars(range(min = 0.0, max = 50_000.0))]
    pub second_place_um: f64,
    /// How far the stage moves the slide for the third place, along y, µm: 0 for none, and
    /// two places with the second.
    #[schemars(range(min = 0.0, max = 50_000.0))]
    pub third_place_um: f64,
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
            third_place_um: THIRD_PLACE_UM,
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
        for (place, um) in [
            (Place::SECOND, self.second_place_um),
            (Place::THIRD, self.third_place_um),
        ] {
            if !(um.is_finite() && (0.0..=50_000.0).contains(&um)) {
                problems.push(format!(
                    "the {} place is 0 to 50,000 µm along {}, not {um}",
                    place.name,
                    place.along.name()
                ));
            }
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

    /// The places beyond the first that its frames are averaged at, in order: the second,
    /// then the third, each unless its distance is 0.
    fn places(&self) -> Vec<Place> {
        [
            Place::SECOND.at(self.second_place_um),
            Place::THIRD.at(self.third_place_um),
        ]
        .into_iter()
        .filter(|place| place.um > 0.0)
        .collect()
    }
}

/// A place a flat's frames are averaged at beyond the first, as its setting names it: the
/// stage moves the slide to it from the first, and back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    /// Which: `second` or `third`.
    name: &'static str,
    /// The axis the slide moves along for it.
    along: Axis,
    /// How far, µm.
    um: f64,
}

impl Place {
    /// The second place, along x.
    const SECOND: Place = Place {
        name: "second",
        along: Axis::X,
        um: 0.0,
    };

    /// The third place, along y, as the second's along x: a stage at the end of one axis
    /// still moves the slide along the other.
    const THIRD: Place = Place {
        name: "third",
        along: Axis::Y,
        um: 0.0,
    };

    /// It, `um` µm from the first place.
    fn at(self, um: f64) -> Place {
        Place { um, ..self }
    }

    /// Where it is from `here`, `sign` times its distance along its axis.
    fn from(&self, here: StagePos, sign: f64) -> StagePos {
        let by = sign * self.um;
        let mut to = here;
        match self.along {
            Axis::X => to.x = Um(to.x.0 + by),
            Axis::Y => to.y = Um(to.y.0 + by),
            Axis::Z => to.z = Um(to.z.0 + by),
        }
        to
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
        let stage = match ctx.stage() {
            Ok(stage) => Some(stage),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                ctx.warn("the instrument has no stage to move the slide: the flat is of one place, so dust on the slide stays in it");
                None
            }
            Err(e) => return Err(e),
        };
        let further = match stage {
            Some(_) => settings.places(),
            None => Vec::new(),
        };
        // Each place's frames counted on from the last's, all of them the whole.
        let all = u64::from(n) * (1 + further.len() as u64);
        let told = |said: &str, done: u64| {
            ctx.progress(Progress::new(said).with_items(done, Some(all)));
        };
        let offset = dark.as_ref().map(frames::values).transpose()?;
        let less = |stack: &Stack| -> Vec<f64> {
            let means = stack.means();
            match &offset {
                Some(d) => means.iter().zip(d).map(|(v, d)| v - d).collect(),
                None => means,
            }
        };
        let at_one = averaged(ctx, &camera, n, |k| {
            told("A flat's frames at its first place", k);
        })?;
        let mut places = vec![Taken {
            place: "first",
            values: less(&at_one),
        }];
        if let Some(stage) = stage {
            for (before, place) in further.iter().enumerate() {
                let before = u64::from(n) * (1 + before as u64);
                let said = format!(
                    "A flat's frames at its {} place, {} µm along {}",
                    place.name,
                    place.um,
                    place.along.name()
                );
                let stack = moved(ctx, &**stage, place, || {
                    averaged(ctx, &camera, n, |k| told(&said, before + k))
                })?;
                places.push(Taken {
                    place: place.name,
                    values: less(&stack),
                });
            }
        }
        let levels: Vec<f64> = (places.iter())
            .map(|taken| brightest(&colours, &taken.values) / full)
            .collect();
        let (combined, moved) = match places.len() {
            1 => (places.remove(0).values, 0.0),
            _ => combine(places, &colours)?,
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

/// The settings' panel: the frames, the second and third places, the versions kept, taking
/// the flat out, and the button that runs it.
fn panel() -> Panel {
    Panel::new(vec![
        Integer::new("frames", "Frames")
            .range(1, i64::from(crate::dark::MOST_FRAMES))
            .into(),
        Number::new("second_place_um", "Second place, µm along x")
            .range(0.0, 50_000.0)
            .into(),
        Number::new("third_place_um", "Third place, µm along y")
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

/// `take`'s frames with the stage moving the slide to `place`, the other way where the stage
/// can't go that way, and back, whatever happens.
fn moved<T>(
    ctx: &Context,
    stage: &dyn Stage,
    place: &Place,
    take: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let here = stage.reading()?.position;
    let name = place.name;
    stage
        .move_to(place.from(here, 1.0), None)
        .or_else(|_| stage.move_to(place.from(here, -1.0), None))
        .map_err(|e| {
            e.context(format!(
                "the stage moving the slide for the flat's {name} place"
            ))
        })?;
    let taken = frames::waited(ctx, stage.wait(MOVE_WAIT, ctx.cancel())).and_then(|_| take());
    let back = stage
        .move_to(here, None)
        .and_then(|()| frames::waited(ctx, stage.wait(MOVE_WAIT, ctx.cancel())));
    let taken = taken?;
    back.map_err(|e| {
        e.context(format!(
            "the stage moving the slide back from the flat's {name} place"
        ))
    })?;
    Ok(taken)
}

/// One of a flat's places' frames, as numbers.
pub(crate) struct Taken {
    /// Which place: `first`, `second` or `third`.
    pub(crate) place: &'static str,
    /// Its frames' mean, less their dark where the set has one.
    pub(crate) values: Vec<f64>,
}

/// The places' samples as one, Tetera's way taken to any number of places: each colour's
/// over its mean at each place; each sample the mean of it at the places whose neighbourhoods
/// are within [`MOVED`] of the brightest place's, as dust only darkens: all of them where
/// they agree, and where they don't, those the slide's dust left clear. In the first place's
/// counts, with the share of the samples where they didn't agree, which moved. Refused if a
/// colour has no light, if more than [`MOVED_MOST`] of the field moved, or if the light
/// changed between any two places. Of two places, P3.06's rule to the bit: their mean where
/// they agree, and the brighter's sample where not.
pub(crate) fn combine(mut places: Vec<Taken>, colours: &Colours) -> Result<(Vec<f64>, f64)> {
    let means: Vec<Vec<f64>> = (places.iter())
        .map(|taken| colours.whole(&taken.values))
        .collect();
    for (c, name) in colours.names.iter().enumerate() {
        if !means.iter().all(|m| m[c] > 0.0) {
            return Err(Error::invalid_argument(format!(
                "the empty view has no {name} above its dark: a flat needs light in every colour"
            )));
        }
    }
    // Each place's samples over their colour's mean there, in place.
    for (taken, m) in places.iter_mut().zip(&means) {
        for (v, c) in taken.values.iter_mut().zip(&colours.of) {
            *v /= m[usize::from(*c)];
        }
    }
    let near: Vec<Vec<f64>> = (places.iter())
        .map(|taken| neighbourhoods(&taken.values, colours))
        .collect();
    let samples = colours.of.len();
    let mut moved = 0usize;
    let mut out = Vec::with_capacity(samples);
    for k in 0..samples {
        let brightest = near.iter().map(|n| n[k]).fold(f64::NEG_INFINITY, f64::max);
        let (mut sum, mut agreeing) = (0.0, 0u32);
        for (taken, near) in places.iter().zip(&near) {
            if brightest - near[k] <= MOVED {
                sum += taken.values[k];
                agreeing += 1;
            }
        }
        if agreeing as usize != places.len() {
            moved += 1;
        }
        out.push(sum / f64::from(agreeing) * means[0][usize::from(colours.of[k])]);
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
        for (i, from) in places.iter().enumerate() {
            for (j, to) in places.iter().enumerate().skip(i + 1) {
                let (was, is) = (means[i][c], means[j][c]);
                if (is - was).abs() > LIGHT_CHANGED * was {
                    return Err(Error::invalid_argument(format!(
                        "the light changed by {:+.1} % in {name} between the flat's {} and {} \
                         places, and {:.0} % is allowed: keep it as it is, and take the flat \
                         again",
                        100.0 * (is / was - 1.0),
                        from.place,
                        to.place,
                        100.0 * LIGHT_CHANGED
                    )));
                }
            }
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

    /// The colours of a `side` × `side` RGGB mosaic.
    fn colours_of(side: usize) -> Colours {
        let sites = Image::new(
            side as u32,
            side as u32,
            Channels::One,
            vec![0u16; side * side],
        );
        let mosaic = Mosaic::new(BayerPattern::Rggb, 12, Sites::from(sites.unwrap())).unwrap();
        Colours::of(&Value::Raw(mosaic)).unwrap()
    }

    /// The colours of a 64 × 64 RGGB mosaic.
    fn colours() -> Colours {
        colours_of(64)
    }

    /// The frames of the places, in order, first, second and third, as `combine` takes them.
    fn taken(places: &[&[f64]]) -> Vec<Taken> {
        (places.iter().zip(["first", "second", "third"]))
            .map(|(values, place)| Taken {
                place,
                values: values.to_vec(),
            })
            .collect()
    }

    /// `values`, of a frame `side` pixels across, in the shadow of a speck of dust at (`x`,
    /// `y`): a Gaussian of σ `sigma` pixels, stopping `depth` of the light at its middle, as
    /// the simulator's specks are (P3.08).
    fn speck(values: &mut [f64], side: usize, (x, y): (f64, f64), sigma: f64, depth: f64) {
        for (k, v) in values.iter_mut().enumerate() {
            let (dx, dy) = ((k % side) as f64 - x, (k / side) as f64 - y);
            *v *= 1.0 - depth * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
        }
    }

    /// Sample `k` of `out` over its colour's mean.
    fn share(out: &[f64], colours: &Colours, k: usize) -> f64 {
        out[k] / colours.whole(out)[usize::from(colours.of[k])]
    }

    /// How far the farthest sample of `out` is from its colour's mean, a share.
    fn farthest(out: &[f64], colours: &Colours) -> f64 {
        let means = colours.whole(out);
        (out.iter().zip(&colours.of))
            .map(|(v, c)| (v / means[usize::from(*c)] - 1.0).abs())
            .fold(0.0, f64::max)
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
        let (out, moved) = combine(taken(&[&one, &two]), &colours).unwrap();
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
        let refused = combine(taken(&[&one, &brighter]), &colours).unwrap_err();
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
        let refused = combine(taken(&[&dirty, &one]), &colours).unwrap_err();
        assert!(
            refused.message().contains("moved with the slide"),
            "{refused}"
        );
    }

    /// P3.06's combination of two places, as it was before the third: the sample at the
    /// place whose neighbourhood is the brighter where they differ by more than [`MOVED`],
    /// and their mean where not.
    fn of_two_as_p306(first: &[f64], second: &[f64], colours: &Colours) -> Vec<f64> {
        let (ones, twos) = (colours.whole(first), colours.whole(second));
        let over = |values: &[f64], means: &[f64]| -> Vec<f64> {
            (values.iter().zip(&colours.of))
                .map(|(v, c)| v / means[usize::from(*c)])
                .collect()
        };
        let (a, b) = (over(first, &ones), over(second, &twos));
        let (near_a, near_b) = (neighbourhoods(&a, colours), neighbourhoods(&b, colours));
        (0..a.len())
            .map(|k| {
                let one = if (near_a[k] - near_b[k]).abs() > MOVED {
                    if near_a[k] > near_b[k] { a[k] } else { b[k] }
                } else {
                    (a[k] + b[k]) / 2.0
                };
                one * ones[usize::from(colours.of[k])]
            })
            .collect()
    }

    /// The side of the frames the specks' tests make: wide enough that a speck shades about
    /// as much of the field as one of the simulator's does of its frame, a percent or so.
    const SIDE: usize = 256;

    /// The sample at (`x`, `y`) of a frame [`SIDE`] pixels across.
    fn at(x: usize, y: usize) -> usize {
        y * SIDE + x
    }

    #[test]
    fn two_places_are_combined_as_p306_combined_them_to_the_bit() {
        let colours = colours_of(SIDE);
        // Noise of its own, the same each run, and specks at each place, two overlapping.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut noisy = || {
            (0..SIDE * SIDE)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    1_000.0 + ((seed >> 33) as f64 / f64::from(1u32 << 31) - 0.5) * 40.0
                })
                .collect::<Vec<f64>>()
        };
        let (mut one, mut two) = (noisy(), noisy());
        speck(&mut one, SIDE, (80.0, 100.0), 7.0, 0.5);
        speck(&mut one, SIDE, (180.0, 190.0), 4.0, 0.3);
        speck(&mut two, SIDE, (86.0, 104.0), 5.0, 0.4);
        speck(&mut two, SIDE, (50.0, 210.0), 6.0, 0.6);
        let (out, moved) = combine(taken(&[&one, &two]), &colours).unwrap();
        assert!(moved > 0.0, "the specks moved");
        assert_eq!(out, of_two_as_p306(&one, &two, &colours));
    }

    #[test]
    fn two_specks_that_overlap_at_the_first_two_places_are_kept_by_two_and_left_out_by_three() {
        let colours = colours_of(SIDE);
        let even = vec![1000.0; SIDE * SIDE];
        // As Checkpoint C's run found: a speck of the slide at each of the first two places,
        // their middles 9 pixels apart in the image, their shadows overlapping; the third
        // place clear there.
        let (mut one, mut two, three) = (even.clone(), even.clone(), even.clone());
        speck(&mut one, SIDE, (124.0, 126.0), 8.0, 0.46);
        speck(&mut two, SIDE, (132.0, 130.0), 6.0, 0.35);
        let between = at(128, 128);
        assert!(one[between] < 650.0 && two[between] < 750.0, "dark at both");
        let (of_two, _) = combine(taken(&[&one, &two]), &colours).unwrap();
        let kept = share(&of_two, &colours, between);
        assert!(kept < 0.8, "two places keep it, {kept:.3} of the mean");
        let (of_three, moved) = combine(taken(&[&one, &two, &three]), &colours).unwrap();
        assert!(moved > 0.0 && moved < MOVED_MOST, "{moved}");
        let left = share(&of_three, &colours, between);
        assert!((left - 1.0).abs() < 0.005, "three leave it out: {left:.4}");
        // Where a place is darker than the brightest by less than the noise allows for, it
        // stays in the mean: no sample is further from its colour's mean than that.
        let farthest = farthest(&of_three, &colours);
        assert!(farthest < MOVED, "{farthest:.4}");
    }

    #[test]
    fn a_speck_at_all_three_places_is_kept_as_the_optics_dust_is() {
        let colours = colours_of(SIDE);
        let even = vec![1000.0; SIDE * SIDE];
        // At the same place in the image at each, as the optics' dust is: every place agrees.
        let mut everywhere = even.clone();
        speck(&mut everywhere, SIDE, (128.0, 128.0), 6.0, 0.5);
        let places = [&everywhere[..], &everywhere[..], &everywhere[..]];
        let (out, moved) = combine(taken(&places), &colours).unwrap();
        assert_eq!(moved, 0.0, "nothing moved");
        let kept = share(&out, &colours, at(128, 128));
        assert!(kept < 0.55, "kept: {kept:.3}");
        // Specks of the slide at all three, overlapping there: kept where every place is
        // dark, as no place is clear of them.
        let (mut one, mut two, mut three) = (even.clone(), even.clone(), even.clone());
        speck(&mut one, SIDE, (124.0, 126.0), 8.0, 0.5);
        speck(&mut two, SIDE, (132.0, 128.0), 8.0, 0.5);
        speck(&mut three, SIDE, (128.0, 133.0), 8.0, 0.5);
        let (out, _) = combine(taken(&[&one, &two, &three]), &colours).unwrap();
        let kept = share(&out, &colours, at(128, 129));
        assert!(kept < 0.7, "kept where all three are dark: {kept:.3}");
    }

    #[test]
    fn a_speck_at_one_place_of_three_is_left_out_as_at_one_of_two() {
        let colours = colours_of(SIDE);
        let even = vec![1000.0; SIDE * SIDE];
        let mut one = even.clone();
        speck(&mut one, SIDE, (128.0, 128.0), 6.0, 0.5);
        for places in [
            &[&one[..], &even[..]][..],
            &[&one[..], &even[..], &even[..]][..],
        ] {
            let (out, moved) = combine(taken(places), &colours).unwrap();
            let n = places.len();
            assert!(moved > 0.0 && moved < MOVED_MOST, "{n} places: {moved}");
            let left = share(&out, &colours, at(128, 128));
            assert!((left - 1.0).abs() < 0.005, "{n} places: {left:.4}");
            let farthest = farthest(&out, &colours);
            assert!(farthest < MOVED, "{n} places: {farthest:.4}");
        }
    }

    #[test]
    fn a_light_that_changed_between_any_two_of_three_places_or_a_dirty_slide_is_refused() {
        let colours = colours();
        let one = vec![1000.0; 64 * 64];
        // Each within 5 % of the first, and 8 % apart.
        let (up, down) = (vec![1040.0; 64 * 64], vec![960.0; 64 * 64]);
        let refused = combine(taken(&[&one, &up, &down]), &colours).unwrap_err();
        let said = "the light changed by -7.7 % in red between the flat's second and third places";
        assert!(refused.message().contains(said), "{refused}");
        // The slide dirty at the third place alone.
        let mut dirty = one.clone();
        for v in &mut dirty[..64 * 8] {
            *v *= 0.85;
        }
        let refused = combine(taken(&[&one, &one, &dirty]), &colours).unwrap_err();
        assert!(
            refused.message().contains("moved with the slide"),
            "{refused}"
        );
    }

    #[test]
    fn settings_kept_before_the_third_place_read_with_it_and_a_distance_of_0_leaves_a_place_out() {
        // As P3.06's `flat` kept them, with no third place.
        let kept = serde_json::json!({
            "frames": 8, "second_place_um": 500.0, "versions_kept": 10, "take_out": false,
        });
        let read: FlatSettings = parse(kept.as_object().unwrap().clone()).unwrap();
        assert_eq!(read.third_place_um, THIRD_PLACE_UM);
        assert_eq!(
            read.places(),
            [Place::SECOND.at(500.0), Place::THIRD.at(THIRD_PLACE_UM)]
        );
        let defaults = FlatSettings::default();
        assert_eq!(
            defaults.places().len(),
            2,
            "three places, the first and two more"
        );
        let two = FlatSettings {
            third_place_um: 0.0,
            ..defaults.clone()
        };
        assert_eq!(two.places(), [Place::SECOND.at(SECOND_PLACE_UM)]);
        let along_y = FlatSettings {
            second_place_um: 0.0,
            ..defaults.clone()
        };
        assert_eq!(along_y.places(), [Place::THIRD.at(THIRD_PLACE_UM)]);
        let one = FlatSettings {
            second_place_um: 0.0,
            ..two
        };
        assert!(one.places().is_empty());
        let wrong = FlatSettings {
            third_place_um: -1.0,
            ..defaults
        };
        assert_eq!(
            wrong.problems(),
            ["the third place is 0 to 50,000 µm along y, not -1"]
        );
        // Each place from the first along its own axis, either way.
        let here = StagePos::new(Um(1.0), Um(2.0), Um(3.0));
        let third = Place::THIRD.at(1_000.0);
        assert_eq!(
            (third.from(here, 1.0), third.from(here, -1.0)),
            (
                StagePos::new(Um(1.0), Um(1_002.0), Um(3.0)),
                StagePos::new(Um(1.0), Um(-998.0), Um(3.0))
            )
        );
        let second = Place::SECOND.at(1_000.0).from(here, 1.0);
        assert_eq!(second, StagePos::new(Um(1_001.0), Um(2.0), Um(3.0)));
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
