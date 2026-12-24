//! The workflow `spiral_scan`: frames along a spiral from where the stage is, into a scan's
//! dataset, and back to the middle.

use crate::settings::{LEAST_SPACING, MOST_FRAMES, MOST_SPACING, SpiralSettings, VERSION};
use crate::{ID, spiral};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Error, ErrorKind, Frame, Id, Result, StagePos, Um, UtcTime};
use tetera_ext_api::data::name::MAX_NAME;
use tetera_ext_api::data::{
    Dataset, DatasetKind, DatasetSpec, DatasetWriter, FrameRecord, FrameShape, Place,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::{Stage, StageCapabilities, StageReading};
use tetera_ext_api::job::{JobResult, LockUse, Progress};
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::{Deserialize, Serialize};
use tetera_ext_api::serde_json;
use tetera_ext_api::ui::panel::{Button, Integer, Number, TextField};
use tetera_ext_api::ui::{Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};

/// What the app says `spiral_scan` does.
const BLURB: &str = "Takes frames along a spiral from where the stage is, into a scan, then \
                     goes back there.";

/// How long a wait for the stage or a frame allows beyond what it should take, for a loaded
/// machine.
pub const SLACK: Duration = Duration::from_secs(10);

/// What a run of `spiral_scan` gives back, as its job's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde")]
#[schemars(crate = "tetera_ext_api::schemars")]
pub struct SpiralOutput {
    /// The scan's dataset.
    pub dataset: Id<Dataset>,
    /// The frames it holds.
    pub frames: u64,
    /// Where the stage was as the run began: the spiral's middle, which it went back to.
    pub centre: StagePos,
    /// How far apart the spiral's turns were, and its frames along it, in µm.
    pub spacing: f64,
}

/// The workflow `spiral_scan`.
pub(crate) struct SpiralScan {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl SpiralScan {
    /// `spiral_scan`, with its settings and their panel.
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<SpiralSettings>(VERSION)?;
        let descriptor =
            WorkflowDescriptor::new(ID, "Spiral scan", Category::Scan, settings.schema().clone())
                .blurb(BLURB)
                .lock(LockUse::Exclusive)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for SpiralScan {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<SpiralSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: SpiralSettings = parse(settings)?;
        ctx.check()?;
        let took = scan(ctx, &settings)?;
        let output = serde_json::to_value(&took)
            .map_err(|e| Error::internal(format!("a spiral scan's output won't serialise: {e}")))?;
        let summary = format!("Took {} frames along a spiral", took.frames);
        Ok(JobResult::summary(summary).with_output(output))
    }
}

/// The settings' panel: the frames, their spacing, the name, and the button that runs it.
pub(crate) fn panel() -> Panel {
    Panel::new(vec![
        Integer::new("frames", "Frames")
            .range(1, i64::from(MOST_FRAMES))
            .into(),
        Number::new("spacing", "Spacing")
            .unit("µm")
            .range(LEAST_SPACING, MOST_SPACING)
            .into(),
        TextField::new("name", "Name")
            .max_length(MAX_NAME as u32)
            .into(),
        Button::new("run", "Scan").into(),
    ])
}

/// A run: the spiral about where the stage is, checked, then a frame at each of its points
/// in turn, and back to the middle.
fn scan(ctx: &Context, settings: &SpiralSettings) -> Result<SpiralOutput> {
    let stage = &**ctx.stage()?;
    let camera = &**ctx.camera()?;
    let caps = stage.capabilities();
    let centre = waited(ctx, stage.wait(SLACK, ctx.cancel()))?.position;
    let targets = points(&caps, centre, settings)?;
    let patience = patience(camera)?;
    let planned = u64::from(settings.frames);
    let mut scan = Scan {
        ctx,
        settings,
        centre,
        writer: None,
    };
    let mut here = centre;
    let taken = (|| {
        for (index, target) in (0_u32..).zip(&targets) {
            ctx.check()?;
            let said = format!("Frame {} of {planned}", index + 1);
            ctx.progress(Progress::new(said).with_items(index.into(), Some(planned)));
            // The first is where the stage is.
            if *target != here {
                go(ctx, stage, &caps, &here, *target)?;
                here = *target;
            }
            scan.write(&frame(ctx, camera, patience)?, index)?;
        }
        Ok(())
    })();
    let dataset = match taken.and_then(|()| scan.finish()) {
        Ok(dataset) => dataset,
        Err(e) => {
            scan.abandon(&e);
            return Err(e);
        }
    };
    let said = Progress::new("Back to the middle").with_items(planned, Some(planned));
    ctx.progress(said);
    go(ctx, stage, &caps, &here, centre)?;
    Ok(SpiralOutput {
        dataset: dataset.id,
        frames: dataset.frames,
        centre,
        spacing: settings.spacing,
    })
}

/// The spiral's points about `centre`, as `settings` lay them out, each checked against the
/// stage's travel: the first beyond it refuses the run, before anything moves.
fn points(
    caps: &StageCapabilities,
    centre: StagePos,
    settings: &SpiralSettings,
) -> Result<Vec<StagePos>> {
    let frames = settings.frames;
    (1..=frames)
        .zip(spiral(settings.spacing))
        .map(|(n, [x, y])| {
            let at = StagePos::new(centre.x + Um(x), centre.y + Um(y), centre.z);
            caps.check_target(&at).map(|()| at).map_err(|e| {
                Error::invalid_argument(format!(
                    "the spiral leaves the stage's travel at frame {n} of {frames}: {}",
                    e.message()
                ))
            })
        })
        .collect()
}

/// Moves the stage from `from` to `to`, and waits until it is there, for as long as the
/// move should take, and [`SLACK`]. A wait cancelled, or that takes too long, halts the
/// stage, and waits for that.
fn go(
    ctx: &Context,
    stage: &dyn Stage,
    caps: &StageCapabilities,
    from: &StagePos,
    to: StagePos,
) -> Result<StageReading> {
    stage.move_to(to, None)?;
    let wait = travel_time(caps, from, &to).saturating_add(SLACK);
    let reached = stage.wait(wait, ctx.cancel());
    if let Err(e) = &reached
        && matches!(e.kind(), ErrorKind::Cancelled | ErrorKind::Timeout)
    {
        let halted = (stage.halt()).and_then(|()| stage.wait(SLACK, &Cancel::new()));
        if let Err(halt) = halted {
            ctx.warn(format!("the stage didn't halt: {halt}"));
        }
    }
    waited(ctx, reached)
}

/// The longest a move from `from` to `to` should take: along each axis in turn, its
/// distance at its fastest, and the time to speed up to that and slow down from it; twice
/// over, for a backlash's extra leg.
pub(crate) fn travel_time(caps: &StageCapabilities, from: &StagePos, to: &StagePos) -> Duration {
    let seconds: f64 = (caps.axes.iter())
        .map(|a| {
            let distance = (a.axis.of(to).um() - a.axis.of(from).um()).abs();
            distance / a.max_speed + 2.0 * a.max_speed / a.acceleration
        })
        .sum();
    Duration::try_from_secs_f64(2.0 * seconds).unwrap_or(Duration::MAX)
}

/// A frame exposed from now: the newest of the preview's while the camera streams, as it
/// does for the server's live image; else a snap.
fn frame(ctx: &Context, camera: &dyn Camera, patience: Duration) -> Result<Frame> {
    match camera.is_streaming() {
        true => ctx.latest_frame(ctx.now(), patience),
        false => ctx.snap(patience),
    }
}

/// How long to wait for a frame from `camera`: two of its frame times, and [`SLACK`].
fn patience(camera: &dyn Camera) -> Result<Duration> {
    let frame_time = camera.capabilities().frame_time(&camera.config())?;
    Ok(frame_time.saturating_mul(2).saturating_add(SLACK))
}

/// `result`, of a wait of a device's given the job's cancel: if the cancel ended it, the
/// job's error, saying why, and the run is told.
fn waited<T>(ctx: &Context, result: Result<T>) -> Result<T> {
    match result {
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(ctx.check().err().unwrap_or(e)),
        result => result,
    }
}

/// A scan being written: its dataset, once its first frame has begun it.
struct Scan<'c, 'a> {
    ctx: &'c Context<'a>,
    settings: &'c SpiralSettings,
    centre: StagePos,
    writer: Option<Box<dyn DatasetWriter + 'a>>,
}

impl Scan<'_, '_> {
    /// Writes `frame`, the spiral's frame `index`, at its site, named for its point: the
    /// first begins the dataset.
    fn write(&mut self, frame: &Frame, index: u32) -> Result<()> {
        let mut record = self.ctx.record(frame, Place::site(index))?;
        record.name = Some(format!("point {}", index + 1));
        let writer = match &mut self.writer {
            Some(writer) => writer,
            None => {
                let spec = spec(self.settings, self.centre, frame, &record);
                self.writer.insert(self.ctx.begin(spec)?)
            }
        };
        writer.write(frame, record).map(drop)
    }

    /// The scan finished, complete.
    fn finish(&mut self) -> Result<Dataset> {
        match &mut self.writer {
            Some(writer) => writer.finish(),
            None => Err(Error::internal("a spiral scan finished with no frame")),
        }
    }

    /// The scan stopped by `e`: incomplete, with every frame written, if it has begun.
    fn abandon(&mut self, e: &Error) {
        if let Some(writer) = &mut self.writer {
            let _ = writer.abandon(&e.to_string());
        }
    }
}

/// The scan's dataset, for frames like `frame`, as `settings` name it, its pixel size from
/// `record`'s objective, with the spiral about `centre` as its plan.
fn spec(
    settings: &SpiralSettings,
    centre: StagePos,
    frame: &Frame,
    record: &FrameRecord,
) -> DatasetSpec {
    let name = match settings.name.is_empty() {
        true => named(frame.meta().exposure_start.utc),
        false => settings.name.clone(),
    };
    let mut spec =
        DatasetSpec::new(name, DatasetKind::Scan).with_shape(FrameShape::of(frame.layout()));
    spec.planned = Some(u64::from(settings.frames));
    spec.pixel_size = pixel_size(record, frame);
    spec.metadata = serde_json::json!({
        "plan": {
            "kind": "spiral",
            "centre": centre,
            "spacing": settings.spacing,
            "frames": settings.frames,
        },
        "settings": settings,
    });
    spec
}

/// A scan's name by when its first frame was taken: `Spiral scan 2026-12-23 22:05:09 UTC`.
pub(crate) fn named(at: UtcTime) -> String {
    let at = at.to_string();
    let (date, time) = at.split_once('T').unwrap_or((at.as_str(), ""));
    let time = time.get(..8).unwrap_or(time).trim_end_matches('Z');
    format!("Spiral scan {date} {time} UTC")
}

/// A pixel's side at the sample: the objective's, binned as `frame` is, if both ways alike.
fn pixel_size(record: &FrameRecord, frame: &Frame) -> Option<Um> {
    let Um(side) = record.objective.as_ref()?.pixel_size?;
    let binning = frame.meta().binning;
    (binning.x == binning.y && binning.x > 0).then(|| Um(side * f64::from(binning.x)))
}
