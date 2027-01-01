//! The workflows `z_stack` and `smart_stack` (ADR-0042): planes through z into a dataset of
//! the kind [`DatasetKind::Stack`], each frame recorded with its plane's number and height
//! above the stack's centre.
//!
//! - **`z_stack`:** planes a step apart, from the lowest up, each reached still and the first
//!   from below; written as each is taken, so that a stack stopped part-way is kept, marked
//!   incomplete, with the planes it took. The stage goes back where it started, from below,
//!   however the run ends, unless a move stopped short.
//! - **`smart_stack`:** a climb through z judged by sharpness ([`crate::smart`]), the planes
//!   it keeps written once it ends, with what each attempt tried in the dataset's metadata.
//!   The stage ends at the focus, from below; without one it goes back where it started, and
//!   the run fails as [`ErrorKind::NotFound`], unless its settings keep the planes about the
//!   sharpest even so.

use crate::autofocus;
use crate::judge::Counts;
use crate::scope::{Scope, Taken};
use crate::search::{Probe, approach};
use crate::settings::{
    MOST_PLANES, MOST_STEP_UM, MOST_TAKE_UP_UM, Origin, SmartStackSettings, VERSION, ZStackSettings,
};
use crate::smart::{Attempt, Climb, Shot, Smart, smart_stack};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Error, ErrorKind, Frame, Id, Result, Um, UtcTime};
use tetera_ext_api::data::{
    Dataset, DatasetKind, DatasetSpec, DatasetWriter, FrameRecord, FrameShape, Place,
};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{
    Button, Fold, Group, Input, Integer, Number, Select, TextField, Toggle,
};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};

/// The basic stack's id.
pub const Z_STACK: &str = "z_stack";

/// The smart stack's id: M4's scans run it at each field.
pub const SMART_STACK: &str = "smart_stack";

/// A plane of a stack, as its job's output and its dataset's metadata say it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaneTaken {
    /// Its number, from 0, the lowest first.
    pub index: u32,
    /// The stage's z, µm.
    pub z_um: f64,
    /// Its height above the stack's centre, µm.
    pub offset_um: f64,
    /// Its sharpness, by the normalised variance for a basic stack, by the smart stack's
    /// measure for a smart one.
    pub sharpness: f64,
}

/// What a run of `z_stack` gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ZStackTaken {
    /// Its dataset.
    pub dataset: Id<Dataset>,
    /// Where the stage started, µm, and is back.
    pub start_um: f64,
    /// Its planes, the lowest first.
    pub planes: Vec<PlaneTaken>,
}

/// What a run of `smart_stack` gives back, as its job's output, and its dataset's metadata
/// records with its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SmartTaken {
    /// Its dataset: none until it is saved.
    pub dataset: Option<Id<Dataset>>,
    /// Whether a plane was in focus: if not, its planes are about the sharpest.
    pub focused: bool,
    /// The focus, µm, the peak of the curve, where the stage is now; None without one.
    pub focus_um: Option<f64>,
    /// Where the stage started, µm.
    pub start_um: f64,
    /// The planes kept, the lowest first.
    pub planes: Vec<PlaneTaken>,
    /// What each attempt tried, in order.
    pub attempts: Vec<Attempt>,
}

/// The workflow `z_stack`.
pub(crate) struct ZStack {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl ZStack {
    /// `z_stack`, its settings at [`VERSION`].
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<ZStackSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            Z_STACK,
            "Z-stack",
            Category::Scan,
            settings.schema().clone(),
        )
        .blurb("Takes planes a step apart through z into one stack")
        .panel(z_panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for ZStack {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<ZStackSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: ZStackSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let mut scope = Scope::new(ctx, Default::default())?;
        let start = scope.z()?;
        let zs = planes(start, &settings);
        let (lo, hi) = (zs[0] - settings.take_up_um, zs[zs.len() - 1]);
        let travel = scope.travel();
        if lo < travel.0 || hi > travel.1 {
            return Err(Error::invalid_argument(format!(
                "a stack from {lo:.1} to {hi:.1} µm, beyond the stage's z travel, {:.1} to \
                 {:.1} µm",
                travel.0, travel.1
            )));
        }
        let mut writer: Option<Box<dyn DatasetWriter + '_>> = None;
        let taken = basic(&mut scope, &settings, start, &zs, &mut writer);
        let taken = taken.and_then(|planes| {
            let back = approach(&mut scope, start, settings.take_up_um);
            back.map(|()| planes)
        });
        let planes = match taken {
            Ok(planes) => planes,
            Err(e) => {
                ctx.warn(format!("the z-stack from {start:.2} µm failed: {e}"));
                if let Some(writer) = &mut writer {
                    let _ = writer.abandon(&e.to_string());
                }
                scope.put_back(start, settings.take_up_um, &e);
                return Err(e);
            }
        };
        let Some(writer) = &mut writer else {
            return Err(Error::internal("a z-stack ended with no plane"));
        };
        let dataset = writer.finish()?;
        let summary = format!(
            "Took a z-stack of {} plane{}, {} µm apart, from {:.2} to {:.2} µm",
            planes.len(),
            if planes.len() == 1 { "" } else { "s" },
            settings.step_um,
            zs[0],
            zs[zs.len() - 1]
        );
        let taken = ZStackTaken {
            dataset: dataset.id,
            start_um: start,
            planes,
        };
        Ok(JobResult::summary(summary).with_output(json(&taken)?))
    }
}

/// The planes of a basic stack from `start`, µm, the lowest first.
fn planes(start: f64, settings: &ZStackSettings) -> Vec<f64> {
    let n = settings.planes as usize;
    let below = match settings.origin {
        Origin::Start => 0.0,
        Origin::Centre => (n - 1) as f64 / 2.0,
        Origin::End => (n - 1) as f64,
    };
    (0..n)
        .map(|k| start + (k as f64 - below) * settings.step_um)
        .collect()
}

/// Each of `zs` taken, from `start`, µm, and written as it is: the dataset begun with the
/// first, into `writer`.
fn basic<'a>(
    scope: &mut Scope<'_, 'a>,
    settings: &ZStackSettings,
    start: f64,
    zs: &[f64],
    writer: &mut Option<Box<dyn DatasetWriter + 'a>>,
) -> Result<Vec<PlaneTaken>> {
    let ctx = scope.ctx();
    let n = zs.len() as u64;
    let centre = (zs[0] + zs[zs.len() - 1]) / 2.0;
    let mut planes = Vec::new();
    for (k, &z) in zs.iter().enumerate() {
        let said = format!("Plane {} of {n} at {z:.2} µm", k + 1);
        ctx.progress(Progress::new(said).with_items(k as u64, Some(n)));
        match k {
            0 => approach(scope, z, settings.take_up_um)?,
            _ => scope.move_to(z)?,
        }
        let at = scope.z()?;
        let (sharpness, Taken { frame, mut record }) = scope.shoot()?;
        let plane = PlaneTaken {
            index: k as u32,
            z_um: at,
            offset_um: at - centre,
            sharpness,
        };
        record.place = Place::plane(plane.index, Um(plane.offset_um));
        let writer = match writer {
            Some(writer) => writer,
            None => {
                let name = named(&settings.name, "Z-stack", &frame);
                let metadata = serde_json::json!({
                    "settings": settings,
                    "start_um": start,
                    "centre_um": centre,
                });
                let spec = spec(name, &frame, &record, n, metadata);
                writer.insert(ctx.begin(spec)?)
            }
        };
        writer.write(&frame, record)?;
        planes.push(plane);
    }
    ctx.progress(Progress::new("Back to the start").with_items(n, Some(n)));
    Ok(planes)
}

/// The workflow `smart_stack`.
pub(crate) struct SmartStack {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl SmartStack {
    /// `smart_stack`, its settings at [`VERSION`].
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<SmartStackSettings>(VERSION)?;
        let descriptor = WorkflowDescriptor::new(
            SMART_STACK,
            "Smart stack",
            Category::Scan,
            settings.schema().clone(),
        )
        .blurb("Climbs through z until a plane is in focus, and keeps the planes about it")
        .panel(smart_panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for SmartStack {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<SmartStackSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: SmartStackSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        let counts = Counts::new(settings.window, settings.planes);
        if (counts.window, counts.keep) != (settings.window as usize, settings.planes as usize) {
            ctx.info(format!(
                "a smart stack judges an odd number of planes, and keeps no more: {} judged, \
                 {} kept",
                counts.window, counts.keep
            ));
        }
        let mut scope = Scope::new(ctx, settings.measure)?;
        let start = scope.z()?;
        let climb = Climb {
            counts,
            step: settings.step_um,
            take_up: settings.take_up_um,
            travel: scope.travel(),
        };
        let found = smart_stack(&mut scope, climb, &mut refocus)
            .and_then(|smart| ended(ctx, &mut scope, &settings, start, smart));
        match found {
            Ok(result) => Ok(result),
            Err(e) => {
                ctx.warn(format!("the smart stack from {start:.2} µm failed: {e}"));
                scope.put_back(start, settings.take_up_um, &e);
                Err(e)
            }
        }
    }
}

/// Autofocus, as its settings are kept, from where the stage is: the focus it found, or None
/// if it found none, the stage back where it started.
fn refocus(scope: &mut Scope) -> Result<Option<f64>> {
    match scope.ctx().run(autofocus::ID, Values::new()) {
        Ok(result) => Ok(result.output.get("z_um").and_then(|z| z.as_f64())),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            scope
                .ctx()
                .info(format!("autofocus between attempts found no focus: {e}"));
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// What a smart stack found, saved: the stage to the focus, from below, or back where it
/// started without one.
fn ended(
    ctx: &Context,
    scope: &mut Scope,
    settings: &SmartStackSettings,
    start: f64,
    smart: Smart<Taken>,
) -> Result<JobResult> {
    let Smart {
        focused,
        focus_um,
        kept,
        centre,
        attempts,
    } = smart;
    let tried: usize = attempts.iter().map(|a| a.planes.len()).sum();
    let said = match focus_um {
        Some(z) => format!("in focus at {z:.2} µm"),
        None => "no focus".to_owned(),
    };
    ctx.info(format!(
        "the smart stack from {start:.2} µm: {} attempt{}, {tried} planes, {said}",
        attempts.len(),
        if attempts.len() == 1 { "" } else { "s" }
    ));
    let back = focus_um.unwrap_or(start);
    ctx.progress(Progress::new(match focus_um {
        Some(_) => "To the focus",
        None => "Back to the start",
    }));
    approach(scope, back, settings.take_up_um)?;
    if !focused && !settings.save_on_failure {
        let last = attempts.last().map(|a| a.from_um).unwrap_or(start);
        return Err(Error::not_found(format!(
            "no focus: no plane was in focus in {} attempt{}, the last from {last:.2} µm; the \
             stage is back where it started",
            attempts.len(),
            if attempts.len() == 1 { "" } else { "s" }
        )));
    }
    let middle = kept.get(centre).map(|s| s.z_um).unwrap_or(back);
    let mut planes = Vec::new();
    let mut taken = Vec::new();
    for (
        i,
        Shot {
            z_um,
            sharpness,
            frame,
        },
    ) in kept.into_iter().enumerate()
    {
        let plane = PlaneTaken {
            index: i as u32,
            z_um,
            offset_um: z_um - middle,
            sharpness,
        };
        planes.push(plane);
        taken.push((plane, frame));
    }
    let mut output = SmartTaken {
        dataset: None,
        focused,
        focus_um,
        start_um: start,
        planes,
        attempts,
    };
    let dataset = save(ctx, settings, &output, taken)?;
    output.dataset = Some(dataset.id);
    let n = output.planes.len();
    let summary = match output.focus_um {
        // Where its planes are, and the focus apart: the plane kept nearest it is within half
        // a step of it, not at it, as the card's position, its first frame's, shows (P4.12).
        Some(z) => format!(
            "Took a smart stack of {}, about the focus at {z:.2} µm",
            planes_said(&output.planes)
        ),
        None => format!(
            "Found no focus, and kept the {n} plane{} about the sharpest",
            if n == 1 { "" } else { "s" }
        ),
    };
    Ok(JobResult::summary(summary).with_output(json(&output)?))
}

/// A stack's planes, as its summary says them: how many, and where, the one's z, or the lowest's
/// and the highest's.
fn planes_said(planes: &[PlaneTaken]) -> String {
    match planes {
        [] => "no plane".to_owned(),
        [one] => format!("1 plane at {:.2} µm", one.z_um),
        [first, .., last] => format!(
            "{} planes from {:.2} to {:.2} µm",
            planes.len(),
            first.z_um,
            last.z_um
        ),
    }
}

/// A smart stack's planes, `taken`, written into a dataset of their own.
fn save(
    ctx: &Context,
    settings: &SmartStackSettings,
    output: &SmartTaken,
    taken: Vec<(PlaneTaken, Taken)>,
) -> Result<Dataset> {
    let Some((_, first)) = taken.first() else {
        return Err(Error::internal("a smart stack kept no plane"));
    };
    let name = named(&settings.name, "Smart stack", &first.frame);
    let metadata = serde_json::json!({
        "settings": settings,
        "focused": output.focused,
        "focus_um": output.focus_um,
        "start_um": output.start_um,
        "attempts": output.attempts,
    });
    let n = taken.len() as u64;
    let spec = spec(name, &first.frame, &first.record, n, metadata);
    let mut writer = ctx.begin(spec)?;
    let written = (|| {
        for (i, (plane, Taken { frame, mut record })) in taken.into_iter().enumerate() {
            let said = format!("Saving plane {} of {n}", i + 1);
            ctx.progress(Progress::new(said).with_items(i as u64, Some(n)));
            record.place = Place::plane(plane.index, Um(plane.offset_um));
            writer.write(&frame, record)?;
        }
        writer.finish()
    })();
    written.inspect_err(|e| {
        let _ = writer.abandon(&e.to_string());
    })
}

/// A stack's dataset, named `name`, of `planned` planes, shaped as `frame`, its pixels'
/// size by `record`'s objective.
fn spec(
    name: String,
    frame: &Frame,
    record: &FrameRecord,
    planned: u64,
    metadata: serde_json::Value,
) -> DatasetSpec {
    let mut spec =
        DatasetSpec::new(name, DatasetKind::Stack).with_shape(FrameShape::of(frame.layout()));
    spec.planned = Some(planned);
    spec.pixel_size = pixel_size(record, frame);
    spec.metadata = metadata;
    spec
}

/// `name`, or else `what` and when `frame` was taken: `Z-stack 2026-12-28 22:05:09 UTC`.
fn named(name: &str, what: &str, frame: &Frame) -> String {
    if !name.is_empty() {
        return name.to_owned();
    }
    let at: UtcTime = frame.meta().exposure_start.utc;
    let at = at.to_string();
    let (date, time) = at.split_once('T').unwrap_or((at.as_str(), ""));
    let time = time.get(..8).unwrap_or(time).trim_end_matches('Z');
    format!("{what} {date} {time} UTC")
}

/// A pixel's side at the sample: the objective's, binned as `frame` is, if both ways alike.
fn pixel_size(record: &FrameRecord, frame: &Frame) -> Option<Um> {
    let Um(side) = record.objective.as_ref()?.pixel_size?;
    let binning = frame.meta().binning;
    (binning.x == binning.y && binning.x > 0).then(|| Um(side * f64::from(binning.x)))
}

/// `value` as JSON.
fn json<T: Serialize>(value: &T) -> Result<serde_json::Value> {
    serde_json::to_value(value)
        .map_err(|e| Error::internal(format!("a stack's result as JSON: {e}")))
}

/// The basic stack's panel.
fn z_panel() -> Panel {
    Panel::new(vec![
        Integer::new("planes", "Planes")
            .range(1, i64::from(MOST_PLANES))
            .into(),
        Number::new("step_um", "Step")
            .unit("µm")
            .range(0.05, MOST_STEP_UM)
            .step(0.5)
            .into(),
        Select::new(
            "origin",
            "Planes",
            [
                ("Above here", "start"),
                ("About here", "centre"),
                ("Below here", "end"),
            ],
        )
        .into(),
        Group::section(
            "More",
            vec![
                Number::new("take_up_um", "Take-up")
                    .unit("µm")
                    .range(0.0, MOST_TAKE_UP_UM)
                    .step(1.0)
                    .help("How far below the first plane the stage goes first, past its play")
                    .into(),
                TextField::new("name", "Name").into(),
            ],
        )
        .fold(Fold::Closed)
        .into(),
        Button::new("run", "Take a z-stack").into(),
    ])
}

/// The smart stack's panel.
fn smart_panel() -> Panel {
    Panel::new(vec![
        Integer::new("planes", "Planes kept")
            .range(1, 9)
            .step(2)
            .into(),
        Number::new("step_um", "Step")
            .unit("µm")
            .range(0.05, MOST_STEP_UM)
            .step(0.5)
            .into(),
        Toggle::new("save_on_failure", "Keep the sharpest without a focus").into(),
        Group::section(
            "More",
            vec![
                Integer::new("window", "Planes judged")
                    .range(3, 9)
                    .step(2)
                    .help("How many of the latest planes it judges together")
                    .into(),
                Select::new("measure", "Sharpness", autofocus::measures()).into(),
                Number::new("take_up_um", "Take-up")
                    .unit("µm")
                    .range(0.0, MOST_TAKE_UP_UM)
                    .step(1.0)
                    .into(),
                TextField::new("name", "Name").into(),
            ],
        )
        .fold(Fold::Closed)
        .into(),
        Button::new("run", "Take a smart stack").into(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_basic_stacks_planes_lie_from_where_it_starts_as_its_origin_says() {
        let at = |origin, planes| {
            let s = ZStackSettings {
                origin,
                planes,
                step_um: 2.0,
                ..ZStackSettings::default()
            };
            planes_of(10.0, &s)
        };
        assert_eq!(at(Origin::Start, 3), [10.0, 12.0, 14.0]);
        assert_eq!(at(Origin::Centre, 3), [8.0, 10.0, 12.0]);
        assert_eq!(at(Origin::Centre, 4), [7.0, 9.0, 11.0, 13.0]);
        assert_eq!(at(Origin::End, 3), [6.0, 8.0, 10.0]);
        assert_eq!(at(Origin::Centre, 1), [10.0]);
    }

    #[test]
    fn a_stacks_planes_are_said_by_where_they_are() {
        let plane = |index: u32, z_um: f64| PlaneTaken {
            index,
            z_um,
            offset_um: z_um - 2.81,
            sharpness: 1.0,
        };
        assert_eq!(planes_said(&[plane(0, 2.81)]), "1 plane at 2.81 µm");
        let three = [plane(0, 0.81), plane(1, 2.81), plane(2, 4.81)];
        assert_eq!(planes_said(&three), "3 planes from 0.81 to 4.81 µm");
        assert_eq!(planes_said(&[]), "no plane");
    }

    fn planes_of(start: f64, s: &ZStackSettings) -> Vec<f64> {
        planes(start, s)
    }

    #[test]
    fn a_datasets_name_is_its_own_or_by_its_first_frames_time() {
        let frame = tetera_ext_api::core::frame::FramePool::new(
            tetera_ext_api::core::FrameLayout::new(tetera_ext_api::core::PixelFormat::Mono8, 4, 4)
                .unwrap(),
            1,
            &tetera_ext_api::core::frame::HostAllocator,
        )
        .unwrap()
        .take()
        .unwrap()
        .freeze();
        assert_eq!(named("Mine", "Z-stack", &frame), "Mine");
        let name = named("", "Z-stack", &frame);
        assert!(
            name.starts_with("Z-stack ") && name.ends_with(" UTC"),
            "{name}"
        );
    }

    #[test]
    fn the_panels_bind_their_settings() {
        for (panel, settings) in [
            (
                z_panel(),
                Settings::typed::<ZStackSettings>(VERSION).unwrap(),
            ),
            (
                smart_panel(),
                Settings::typed::<SmartStackSettings>(VERSION).unwrap(),
            ),
        ] {
            let json = serde_json::to_value(&panel).unwrap().to_string();
            let schema = serde_json::to_value(settings.schema()).unwrap().to_string();
            for bind in ["planes", "step_um", "take_up_um", "name"] {
                assert!(json.contains(&format!("\"{bind}\"")), "{bind}");
                assert!(schema.contains(&format!("\"{bind}\"")), "{bind}");
            }
        }
    }
}
