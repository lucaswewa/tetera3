//! The workflow `sequence` (ADR-0050): its descriptor and panel, and its run, which waits for
//! each point on the job's clock, autofocuses if asked, takes the point's frame, and hands it
//! to the writer behind it.

use crate::behind::{self, Handed, Taken, Written};
use crate::cards;
use crate::record::{Ended, PointTaken, RECORD, SequenceOutput, SequenceRecord, named, spoken};
use crate::schedule::{Due, Schedule};
use crate::settings::{
    LEAST_INTERVAL_S, LEAST_RANGE_UM, MOST_DURATION_S, MOST_INTERVAL_S, MOST_RANGE_UM,
    SequenceSettings, VERSION,
};
use crate::{AUTOFOCUS, ID};
use std::sync::mpsc::SyncSender;
use std::time::Duration;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::units::duration_ms;
use tetera_ext_api::core::{
    Cancel, Error, ErrorKind, Frame, FramePool, Result, Timestamp, Um, UtcTime,
};
use tetera_ext_api::data::name::MAX_NAME;
use tetera_ext_api::data::{
    ArtifactKind, Dataset, DatasetKind, DatasetSpec, FrameRecord, FrameShape, NewArtifact, Place,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Element, Input, Number, TextField, Toggle};
use tetera_ext_api::ui::{Condition, Panel, Settings, Values};
use tetera_ext_api::workflow::{Category, Context, Workflow, WorkflowDescriptor, parse};
use tetera_wf_capture::SLACK;

/// What the workflow does, for people.
const BLURB: &str = "A frame at each interval for a while, autofocused first if asked: a timelapse";

/// What a wait of the run's own says when the writer, not the job's cancel, ended it: the
/// writer's own error is what the run gives back.
const WRITER_STOPPED: &str = "the sequence's writer stopped";

/// The workflow `sequence`.
pub(crate) struct Sequence {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl Sequence {
    /// `sequence`, with its settings and panel.
    pub(crate) fn new() -> Result<Self> {
        let settings = Settings::typed::<SequenceSettings>(VERSION)?;
        let descriptor =
            WorkflowDescriptor::new(ID, "Sequence", Category::Capture, settings.schema().clone())
                .blurb(BLURB)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
        })
    }
}

impl Workflow for Sequence {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<SequenceSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: SequenceSettings = parse(settings)?;
        settings.check()?;
        ctx.check()?;
        Run::new(ctx, settings)?.run()
    }
}

/// Its panel: the interval, the duration in hours, minutes and seconds, the autofocus and
/// its range, a name, and a button to start it.
fn panel() -> Panel {
    let focusing = || Condition::equals("autofocus", true);
    Panel::new(vec![
        Number::new("interval_s", "Interval")
            .unit("s")
            .range(LEAST_INTERVAL_S, MOST_INTERVAL_S)
            .step(0.5)
            .help("The time from one frame to the next")
            .into(),
        Number::new("duration_s", "Duration")
            .range(0.0, MOST_DURATION_S)
            .step(1.0)
            .duration_hms()
            .help("How long it runs: a frame at its start, then one each interval within it")
            .into(),
        Toggle::new("autofocus", "Autofocus before each frame").into(),
        Element::from(
            Number::new("autofocus_range_um", "Autofocus range")
                .unit("µm")
                .range(LEAST_RANGE_UM, MOST_RANGE_UM)
                .step(1.0)
                .help("How far each autofocus searches, centred on where the stage is"),
        )
        .when(focusing()),
        TextField::new("name", "Name")
            .max_length(MAX_NAME as u32)
            .into(),
        Button::new("run", "Start the sequence").into(),
    ])
}

/// A run of the sequence: its schedule from its start, what it has taken and skipped, and
/// its own token of waits, which the job's cancel and the writer each end.
struct Run<'c, 'a> {
    ctx: &'c Context<'a>,
    settings: SequenceSettings,
    schedule: Schedule,
    points: u64,
    start: Timestamp,
    stop: Cancel,
    taken: Vec<PointTaken>,
    skipped: Vec<u64>,
    begun: bool,
}

impl<'c, 'a> Run<'c, 'a> {
    /// A run of `settings`, starting now.
    fn new(ctx: &'c Context<'a>, settings: SequenceSettings) -> Result<Self> {
        let schedule = settings.schedule()?;
        Ok(Self {
            ctx,
            points: schedule.points(),
            schedule,
            settings,
            start: ctx.clock().stamp(),
            stop: Cancel::new(),
            taken: Vec::new(),
            skipped: Vec::new(),
            begun: false,
        })
    }

    /// Its points, each frame written behind it as it goes, then its end.
    fn run(mut self) -> Result<JobResult> {
        let ctx = self.ctx;
        let _cancel = ctx.cancel().on_cancel({
            let stop = self.stop.clone();
            move || stop.cancel()
        });
        ctx.info(self.plan());
        let (hand, handed) = behind::queue();
        let stop = self.stop.clone();
        let (ran, written) = std::thread::scope(|s| {
            let writer = s.spawn(move || behind::write(ctx, handed, &stop));
            let ran = self.points(&hand);
            // The writer writes what is still waiting, then ends.
            drop(hand);
            let written = writer.join().unwrap_or_else(|_| Written::panicked());
            (ran, written)
        });
        self.end(ran, written)
    }

    /// What it will do, for the log.
    fn plan(&self) -> String {
        let focus = match self.settings.autofocus {
            true => format!(
                "autofocused before each over {} µm",
                self.settings.autofocus_range_um
            ),
            false => "without autofocus".to_owned(),
        };
        format!(
            "A sequence of {} points, every {} for {}, {focus}",
            self.points,
            spoken(self.schedule.interval()),
            spoken(self.schedule.duration())
        )
    }

    /// The time since it started.
    fn elapsed(&self) -> Duration {
        self.ctx.now().saturating_since(self.start.mono)
    }

    /// Each point as it is due, or skipped once its interval has passed, until the last.
    fn points(&mut self, hand: &SyncSender<Handed<'a>>) -> Result<()> {
        let mut next = 0;
        loop {
            match self.schedule.due(self.elapsed(), next) {
                Due::Wait(_) => self.wait_for(next)?,
                Due::Run { index, .. } => {
                    self.skip(next, index);
                    self.point(index, hand)?;
                    next = index + 1;
                }
                Due::Done { .. } => {
                    self.skip(next, self.points);
                    return Ok(());
                }
            }
        }
    }

    /// Waits until point `point` is due, unless the job is cancelled or the writer stops
    /// first.
    fn wait_for(&self, point: u64) -> Result<()> {
        let at = self.schedule.at(point);
        self.progress(
            format!("Waiting for point {point}, at {}", spoken(at)),
            "waiting",
        );
        let deadline = self.start.mono.saturating_add(at);
        match self.ctx.clock().wait_until(deadline, &self.stop) {
            Ok(_) => Ok(()),
            Err(_) => Err(self.stopped()),
        }
    }

    /// Why one of the run's own waits ended early: the job's cancel, saying why; or else the
    /// writer, whose error is said at the end.
    fn stopped(&self) -> Error {
        match self.ctx.check() {
            Err(cancelled) => cancelled,
            Ok(()) => Error::internal(WRITER_STOPPED),
        }
    }

    /// Skips the points from `from` up to `to`, whose intervals have passed, saying so.
    fn skip(&mut self, from: u64, to: u64) {
        if from >= to {
            return;
        }
        let points: Vec<u64> = (from..to).collect();
        let (whose, them) = match points.len() {
            1 => ("its interval", "it"),
            _ => ("their intervals", "them"),
        };
        self.ctx.warn(format!(
            "Skipped {}: {whose} passed while the work before {them} ran",
            named(&points)
        ));
        self.skipped.extend(points);
    }

    /// Point `point`: autofocus if asked, its frame taken, recorded and handed to the writer.
    fn point(&mut self, point: u64, hand: &SyncSender<Handed<'a>>) -> Result<()> {
        let due = self.schedule.at(point);
        let (focus_um, autofocus_error) = match self.settings.autofocus {
            true => self.autofocus(point)?,
            false => (None, None),
        };
        self.progress(format!("Point {point}: taking its frame"), "capturing");
        let frame =
            (self.frame()).map_err(|e| e.context(format!("taking point {point}'s frame")))?;
        let exposed = (frame.meta().exposure_start.mono).saturating_since(self.start.mono);
        let index = u32::try_from(point)
            .map_err(|_| Error::internal(format!("point {point} is past a sequence's last")))?;
        let record = (self.ctx.record(&frame, Place::point(index, exposed)))
            .map_err(|e| e.context(format!("recording point {point}'s frame")))?;
        if !self.begun {
            let writer = (self.ctx.begin(self.spec(&frame, &record)))
                .map_err(|e| e.context("beginning the sequence's dataset"))?;
            self.begun = true;
            handed(hand, Handed::Begun(writer))?;
        }
        handed(
            hand,
            Handed::Taken(Box::new(Taken {
                point,
                frame,
                record,
            })),
        )?;
        let late = exposed.saturating_sub(due);
        let focused = match focus_um {
            Some(z) => format!(", focused at z = {z:.2} µm"),
            None => String::new(),
        };
        let when = match late < Duration::from_millis(1) {
            true => "on its time".to_owned(),
            false => format!("{} after its time", spoken(late)),
        };
        self.ctx
            .info(format!("Point {point} taken {when}{focused}"));
        self.taken.push(PointTaken {
            point,
            due_ms: due,
            exposed_ms: exposed,
            frame: None,
            focus_um,
            autofocus_error,
        });
        Ok(())
    }

    /// Autofocus before point `point`'s frame, by its ID, over the range asked: where it put
    /// the stage, or why it failed, which is said and lets the frame be taken all the same.
    /// A cancel ends the sequence.
    fn autofocus(&self, point: u64) -> Result<(Option<f64>, Option<String>)> {
        self.progress(format!("Point {point}: focusing"), "focusing");
        let mut given = Values::new();
        given.insert(
            "range_um".to_owned(),
            self.settings.autofocus_range_um.into(),
        );
        match self.ctx.run(AUTOFOCUS, given) {
            Ok(result) => Ok((result.output.get("z_um").and_then(|z| z.as_f64()), None)),
            Err(e) if self.ctx.is_cancelled() => Err(e),
            Err(e) => {
                self.ctx.warn(format!(
                    "Point {point}: autofocus failed, so its frame is taken where the stage is: \
                     {e}"
                ));
                Ok((None, Some(e.to_string())))
            }
        }
    }

    /// A frame of the camera's, from the preview's stream while it streams, else snapped,
    /// copied out of the camera's pool so that frames waiting hold none of its buffers.
    fn frame(&self) -> Result<Frame> {
        let ctx = self.ctx;
        let camera = ctx.camera()?;
        let wait = patience(&**camera)?;
        let since = ctx.now();
        let frame = match camera.is_streaming() {
            true => ctx.latest_frame(since, wait),
            // A stream started since it looked.
            false => match ctx.snap(wait) {
                Err(e) if e.kind() == ErrorKind::Busy && camera.is_streaming() => {
                    ctx.latest_frame(since, wait)
                }
                snapped => snapped,
            },
        }?;
        copied(&frame)
    }

    /// The dataset, for frames like `frame`, its pixel size from `record`'s objective,
    /// planned to hold a frame for each point.
    fn spec(&self, frame: &Frame, record: &FrameRecord) -> DatasetSpec {
        let name = match self.settings.name.is_empty() {
            true => named_by(self.start.utc),
            false => self.settings.name.clone(),
        };
        let mut spec = DatasetSpec::new(name, DatasetKind::Sequence)
            .with_shape(FrameShape::of(frame.layout()));
        spec.planned = Some(self.points);
        spec.pixel_size = pixel_size(record, frame);
        spec.metadata = serde_json::json!({
            "settings": self.settings,
            "points": self.points,
            "interval_ms": duration_ms(self.schedule.interval()),
            "last_ms": duration_ms(self.schedule.last()),
            "started": self.start.utc,
        });
        spec
    }

    /// Says how far it has got: the frames taken, of the points not skipped.
    fn progress(&self, message: String, phase: &str) {
        let expected = self.points - self.skipped.len() as u64;
        let done = self.taken.len() as u64;
        self.ctx.progress(
            Progress::new(message)
                .in_phase(phase)
                .with_items(done, Some(expected))
                .with_fraction(done as f64 / expected.max(1) as f64),
        );
    }

    /// The frames, the points skipped and the time, in words: how the run's end says them.
    fn tally(&self, frames: u64, ran: Duration, ended: Ended) -> String {
        let skipped = match self.skipped.is_empty() {
            true => "none".to_owned(),
            false => named(&self.skipped),
        };
        let (frames, points) = (counted(frames, "frame"), counted(self.points, "point"));
        let mut said = match ended {
            Ended::Complete => format!(
                "Took {frames} of its {points} in {}, skipping {skipped}",
                spoken(ran)
            ),
            _ => format!(
                "the sequence kept {frames} of its {points}, skipping {skipped}, and ran {}",
                spoken(ran)
            ),
        };
        let failed: Vec<u64> = (self.taken.iter())
            .filter(|t| t.autofocus_error.is_some())
            .map(|t| t.point)
            .collect();
        let whose = match failed.len() {
            1 => "its frame was",
            _ => "their frames were",
        };
        if !failed.is_empty() {
            said.push_str(&format!(
                "; autofocus failed at {}, and {whose} taken all the same",
                named(&failed)
            ));
        }
        said
    }

    /// Its end, once the writer has written all it could: the dataset closed with its record,
    /// complete if every point ran or was skipped, and incomplete, saying why, if it was
    /// cancelled or failed.
    fn end(mut self, ran: Result<()>, written: Written<'a>) -> Result<JobResult> {
        let ctx = self.ctx;
        let ran_for = self.elapsed();
        let frames = written.frames;
        for (frame, taken) in (0..frames).zip(self.taken.iter_mut()) {
            taken.frame = Some(frame);
        }
        // The writer's failure first: the run stopped for it.
        let failure = match (written.failed, ran) {
            (Some(e), _) => Some(e),
            (None, Err(e)) => Some(e),
            (None, Ok(())) => None,
        };
        let ended = match &failure {
            None => Ended::Complete,
            Some(e) if e.kind() == ErrorKind::Cancelled => Ended::Cancelled,
            Some(_) => Ended::Failed,
        };
        let tally = self.tally(frames, ran_for, ended);
        let failure = failure.map(|e| match ended {
            Ended::Cancelled => Error::cancelled(format!("{e}: {tally}")),
            _ => e.context(tally.clone()),
        });
        let reason = failure.as_ref().map(Error::to_string);
        let record = SequenceRecord {
            settings: self.settings.clone(),
            points: self.points,
            started: self.start.utc,
            ran_ms: ran_for,
            taken: self.taken.clone(),
            skipped: self.skipped.clone(),
            ended,
            reason: reason.clone(),
        };
        let Some(mut writer) = written.writer else {
            // No dataset was begun: no frame was taken, or the store refused it.
            let failure = failure
                .unwrap_or_else(|| Error::internal("the sequence ended with no frame taken"));
            ctx.info(format!("The sequence ended: {failure}"));
            return Err(failure);
        };
        let closed = match &reason {
            None => (attach(&mut *writer, &record)).and_then(|()| writer.finish()),
            Some(reason) => {
                if let Err(e) = attach(&mut *writer, &record) {
                    ctx.warn(format!("The sequence's record wasn't kept: {e}"));
                }
                writer.abandon(reason)
            }
        };
        let dataset = match (closed, failure) {
            (Ok(dataset), None) => dataset,
            (Err(e), None) => {
                let kept = self.tally(frames, ran_for, Ended::Failed);
                let e = e.context("closing the sequence's dataset").context(kept);
                let _ = writer.abandon(&e.to_string());
                ctx.info(format!("The sequence ended: {e}"));
                return Err(e);
            }
            (closed, Some(failure)) => {
                if let Err(e) = closed {
                    ctx.warn(format!("The sequence's dataset wasn't closed: {e}"));
                }
                ctx.info(format!("The sequence ended: {failure}"));
                return Err(failure);
            }
        };
        ctx.info(&tally);
        let output = SequenceOutput::of(&dataset, &record);
        let output = serde_json::to_value(&output)
            .map_err(|e| Error::internal(format!("a sequence's output won't serialise: {e}")))?;
        Ok(JobResult::summary(tally).with_output(output))
    }
}

impl SequenceOutput {
    /// The output of a run that wrote `dataset`, as its `record` says it ran.
    fn of(dataset: &Dataset, record: &SequenceRecord) -> Self {
        Self {
            dataset: dataset.id,
            frames: dataset.frames,
            points: record.points,
            skipped: record.skipped.clone(),
            autofocus_failed: record.autofocus_failed(),
            ran_ms: record.ran_ms,
            downloads: cards::downloads(),
        }
    }
}

/// Hands `handed` to the writer, waiting for room: if it has stopped, the run stops too, and
/// the writer's error is what is said.
fn handed<'a>(hand: &SyncSender<Handed<'a>>, handed: Handed<'a>) -> Result<()> {
    hand.send(handed)
        .map_err(|_| Error::internal(WRITER_STOPPED))
}

/// Attaches `record` to the dataset, as [`RECORD`].
fn attach(
    writer: &mut dyn tetera_ext_api::data::DatasetWriter,
    record: &SequenceRecord,
) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(record)
        .map_err(|e| Error::internal(format!("a sequence's record won't serialise: {e}")))?;
    let mut artifact = NewArtifact::new(RECORD, ArtifactKind::Report, "application/json");
    artifact.summary =
        "The sequence's settings, each point taken and skipped, and how it ended".to_owned();
    writer.attach(artifact, &bytes)?;
    Ok(())
}

/// `n` of `what`, for people: `1 frame`, `7 frames`.
fn counted(n: u64, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        _ => format!("{n} {what}s"),
    }
}

/// A dataset's name by when the sequence started: `Sequence 2026-12-31 10:00:00 UTC`.
fn named_by(at: UtcTime) -> String {
    let at = at.to_string();
    let (date, time) = at.split_once('T').unwrap_or((at.as_str(), ""));
    let time = time.get(..8).unwrap_or(time).trim_end_matches('Z');
    format!("Sequence {date} {time} UTC")
}

/// A pixel's side at the sample: the objective's, binned as `frame` is, if both ways alike.
fn pixel_size(record: &FrameRecord, frame: &Frame) -> Option<Um> {
    let Um(side) = record.objective.as_ref()?.pixel_size?;
    let binning = frame.meta().binning;
    (binning.x == binning.y && binning.x > 0).then(|| Um(side * f64::from(binning.x)))
}

/// How long to wait for a frame from `camera`: two of its frame times, and [`SLACK`].
fn patience(camera: &dyn Camera) -> Result<Duration> {
    let frame_time = camera.capabilities().frame_time(&camera.config())?;
    Ok(frame_time.saturating_mul(2).saturating_add(SLACK))
}

/// `frame`'s pixels and metadata in a buffer of their own, out of the pool it came from
/// (P3.03's `scope`), so that frames waiting to be written hold none of the camera's.
fn copied(frame: &Frame) -> Result<Frame> {
    let pool = FramePool::new(*frame.layout(), 1, &HostAllocator)?;
    let mut copy = pool.take()?;
    copy.data_mut().copy_from_slice(frame.data());
    *copy.meta_mut() = frame.meta().clone();
    Ok(copy.freeze())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sequence_is_named_by_when_it_started() {
        let at = UtcTime::from_unix_nanos(1_798_711_200_123_000_000);
        assert_eq!(named_by(at), "Sequence 2026-12-31 10:00:00 UTC");
    }

    #[test]
    fn its_descriptor_and_panel_pass_their_checks() {
        let sequence = Sequence::new().unwrap();
        let descriptor = sequence.descriptor();
        assert_eq!(descriptor.id, ID);
        assert_eq!(descriptor.category, Category::Capture);
        assert!(
            descriptor.problems().is_empty(),
            "{:?}",
            descriptor.problems()
        );
        let defaults = serde_json::to_value(SequenceSettings::default()).unwrap();
        let serde_json::Value::Object(values) = defaults else {
            panic!("settings are an object")
        };
        sequence.check(&values).unwrap();
        let mut bad = values.clone();
        bad.insert("interval_s".to_owned(), 0.25.into());
        let refused = sequence.check(&bad).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument);
        assert!(refused.message().starts_with("interval_s: "), "{refused}");
    }
}
