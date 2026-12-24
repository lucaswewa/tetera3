//! The workflow `capture`, on the instrument's acquisition: a capture of one frame, or a
//! burst of several, each into a dataset of its own.
//!
//! **A capture** goes through the acquisition's capture buffer, as OpenFlexure's
//! `capture_to_memory` and `save_from_memory` do: the first frame the camera exposes from
//! now, or a snap while the stream is off, held in memory, which tells the app's live image
//! to flash (P1.23); then saved, and only then taken out of the buffer. A capture whose save
//! fails is taken out all the same, as nothing would save it later. Its dataset holds the
//! frame and its record, its preview, `preview.jpg`, and its thumbnail.
//!
//! **A burst** takes every frame the stream gives from now, through a lossless subscription
//! to the frame bus: a reader copies each out of the camera's pool as it comes, so that a
//! store slower than the camera holds the copies up in memory, up to [`QUEUED`], rather
//! than making the camera drop frames. With the stream off, it snaps them one after
//! another. Its dataset is begun with its first frame, which gets its preview and the
//! thumbnail at once; the rest get theirs once every frame is written, read back from the
//! store, so that making them never holds up the frames. A burst cancelled or failing
//! part-way is abandoned: kept, marked incomplete, with every frame written. Frames the
//! camera lost between the burst's are counted, as `missing`.
//!
//! **The flash**, for a capture: the light's channel on for long enough to light the first
//! frame the camera exposes from now, whole, which is two of its frame times and its
//! exposure; then a check that it did, from the frame's own times. The channel is recorded
//! as flashed, at the flash's level. The run waits for the flash to end before it ends.

use crate::cards;
use crate::preview::{self, Packed};
use crate::settings::{CaptureSettings, MOST_FRAMES, VERSION};
use crate::{ID, PREVIEW};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;
use tetera_acquire::capture::copied;
use tetera_acquire::{Acquisition, Lossless};
use tetera_ext_api::core::frame::PixelView;
use tetera_ext_api::core::{Cancel, Error, ErrorKind, Frame, Id, MonoTime, Result, Um, UtcTime};
use tetera_ext_api::data::card::Download;
use tetera_ext_api::data::name::MAX_NAME;
use tetera_ext_api::data::record::LightRecord;
use tetera_ext_api::data::{
    ArtifactKind, Dataset, DatasetKind, DatasetSpec, DatasetWriter, FrameRecord, FrameShape,
    NewArtifact, Place,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::illumination::Illumination;
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::ui::panel::{Button, Element, Integer, Slider, TextField, Toggle};
use tetera_ext_api::ui::{Condition, Panel, Settings, Values};
use tetera_workflow_api::workflow::parse;
use tetera_workflow_api::{Category, Context, Workflow, WorkflowDescriptor};

/// What the app says `capture` does.
const BLURB: &str = "Takes a full-resolution raw frame into the Gallery, with its record, a \
                     preview and a thumbnail, flashing the light if asked; or a burst of \
                     frames, as fast as the camera gives them.";

/// How long a wait for a frame allows beyond two of the camera's frame times, for a loaded
/// machine.
pub const SLACK: Duration = Duration::from_secs(10);

/// The most a burst holds in memory: copies of frames waiting to be written, 512 MiB.
pub const QUEUED: usize = 512 << 20;

/// What a run of `capture` gives back, as its job's output: the dataset it wrote, and what
/// of it can be downloaded, as its card has them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureOutput {
    /// The dataset.
    pub dataset: Id<Dataset>,
    /// A capture or a burst.
    pub kind: DatasetKind,
    /// The frames it holds.
    pub frames: u64,
    /// The frames the camera lost between a burst's, as their metadata says.
    pub missing: u64,
    /// What can be downloaded of it, its primary first: the Gallery serves each.
    pub downloads: Vec<Download>,
}

impl CaptureOutput {
    /// The output of a run that wrote `dataset`, the camera losing `missing` frames between
    /// its frames.
    fn of(dataset: &Dataset, missing: u64) -> Self {
        let downloads = match dataset.kind {
            DatasetKind::Burst => cards::burst_downloads(),
            _ => cards::capture_downloads(),
        };
        Self {
            dataset: dataset.id,
            kind: dataset.kind,
            frames: dataset.frames,
            missing,
            downloads,
        }
    }

    /// What it was, in a sentence, for the job's summary.
    pub fn summary(&self) -> String {
        match self.kind {
            DatasetKind::Burst if self.missing > 0 => format!(
                "Captured a burst of {} frames; the camera lost {} between them",
                self.frames, self.missing
            ),
            DatasetKind::Burst => format!("Captured a burst of {} frames", self.frames),
            _ => "Captured a frame".to_owned(),
        }
    }
}

/// The workflow `capture`, on the instrument's acquisition.
pub(crate) struct Capture {
    descriptor: WorkflowDescriptor,
    settings: Settings,
    acquisition: Arc<Acquisition>,
}

impl Capture {
    /// `capture`, taking its frames through `acquisition`.
    pub(crate) fn new(acquisition: Arc<Acquisition>) -> Result<Self> {
        let settings = Settings::typed::<CaptureSettings>(VERSION)?;
        let descriptor =
            WorkflowDescriptor::new(ID, "Capture", Category::Capture, settings.schema().clone())
                .blurb(BLURB)
                .panel(panel());
        Ok(Self {
            descriptor,
            settings,
            acquisition,
        })
    }

    /// The camera the acquisition streams.
    fn camera(&self) -> Result<&Arc<dyn Camera>> {
        (self.acquisition.camera())
            .ok_or_else(|| Error::not_found("the instrument has no camera to capture with"))
    }

    /// One frame, through the capture buffer, into a dataset of its own.
    fn capture(&self, ctx: &Context, settings: &CaptureSettings) -> Result<CaptureOutput> {
        let camera = self.camera()?;
        let wait = patience(&**camera)?;
        let flash = match settings.flash {
            true => Some(Flash::start(ctx, &**camera, settings)?),
            false => None,
        };
        ctx.progress(Progress::new("Capturing").with_items(0, Some(1)));
        let captures = self.acquisition.captures();
        let taken = (self.acquisition).capture_to_memory(captures.len() + 1, wait, ctx.cancel());
        let saved = waited(ctx, taken).and_then(|id| {
            let saved = self.acquisition.save_from_memory(Some(id), |_, frame| {
                if let Some(flash) = &flash {
                    flash.lit(frame)?;
                }
                save(ctx, settings, frame, flash.as_ref())
            });
            if saved.is_err() {
                // Nothing would save it later.
                captures.take(Some(id));
            }
            saved
        });
        if let Some(flash) = &flash {
            flash.end(ctx);
        }
        saved
    }

    /// `settings.frames` frames, into a dataset of their own: the stream's, if it is on,
    /// else snapped. Its previews once they are all written.
    fn burst(&self, ctx: &Context, settings: &CaptureSettings) -> Result<CaptureOutput> {
        let camera = self.camera()?;
        let wait = patience(&**camera)?;
        let planned = u64::from(settings.frames);
        let mut burst = Burst {
            ctx,
            settings,
            planned,
            writer: None,
            shape: None,
            missing: 0,
        };
        let taken = if self.acquisition.is_streaming() {
            let bytes = (camera.capabilities().layout(&camera.config()))
                .map_or(QUEUED, |layout| layout.bytes());
            self.streamed(ctx, &mut burst, wait, bytes)
        } else {
            snapped(ctx, &mut burst, wait)
        };
        let finished = taken
            .and_then(|()| burst.previews())
            .and_then(|()| burst.finish());
        match finished {
            Ok(dataset) => Ok(CaptureOutput::of(&dataset, burst.missing)),
            Err(e) => {
                burst.abandon(&e);
                Err(e)
            }
        }
    }

    /// The burst's frames from the stream, from now: a reader copies each out of the
    /// camera's pool as it comes, `bytes` each, and this thread writes them.
    fn streamed(
        &self,
        ctx: &Context,
        burst: &mut Burst<'_, '_>,
        wait: Duration,
        bytes: usize,
    ) -> Result<()> {
        let frames = self.acquisition.bus().subscribe_lossless();
        let since = ctx.now();
        let stop = Cancel::new();
        let _job = ctx.cancel().on_cancel({
            let stop = stop.clone();
            move || stop.cancel()
        });
        let planned = burst.planned;
        let room = (QUEUED / bytes.max(1)).clamp(1, planned as usize);
        let (send, taken) = sync_channel(room);
        std::thread::scope(|s| {
            let stop = &stop;
            s.spawn(move || read(frames, since, planned, wait, stop, send));
            let written = (|| {
                for _ in 0..planned {
                    let frame = (taken.recv()).map_err(|_| {
                        Error::internal("the burst's reader ended before its frames")
                    })?;
                    burst.write(&waited(ctx, frame)?)?;
                    ctx.check()?;
                }
                Ok(())
            })();
            // The reader ends, whether it waits for a frame or for room to put one.
            stop.cancel();
            drop(taken);
            written
        })
    }
}

impl Workflow for Capture {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn check(&self, settings: &Values) -> Result<()> {
        parse::<CaptureSettings>(settings.clone())?.check()
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let settings: CaptureSettings = parse(settings)?;
        ctx.check()?;
        let took = match settings.is_burst() {
            true => self.burst(ctx, &settings)?,
            false => self.capture(ctx, &settings)?,
        };
        let output = serde_json::to_value(&took)
            .map_err(|e| Error::internal(format!("a capture's output won't serialise: {e}")))?;
        Ok(JobResult::summary(took.summary()).with_output(output))
    }
}

/// The settings' panel: the frames, the name, the flash, and the button that runs it.
fn panel() -> Panel {
    let flashing = || Condition::equals("flash", true);
    Panel::new(vec![
        Integer::new("frames", "Frames")
            .range(1, i64::from(MOST_FRAMES))
            .into(),
        TextField::new("name", "Name")
            .max_length(MAX_NAME as u32)
            .into(),
        Toggle::new("flash", "Flash").into(),
        Element::from(TextField::new("flash_channel", "Flash channel")).when(flashing()),
        Element::from(Slider::new("flash_level", "Flash level", 0.0, 1.0).step(0.01))
            .when(flashing()),
        Button::new("run", "Capture").into(),
    ])
}

/// A capture's `frame` into a dataset of its own, lit by `flash` if there was one.
fn save(
    ctx: &Context,
    settings: &CaptureSettings,
    frame: &Frame,
    flash: Option<&Flash>,
) -> Result<CaptureOutput> {
    let mut record = ctx.record(frame, Place::default())?;
    if let Some(flash) = flash {
        flash.mark(&mut record);
    }
    let spec = spec(DatasetKind::Capture, settings, frame, &record, 1);
    let mut writer = ctx.begin(spec)?;
    let written = (|| {
        writer.write(frame, record)?;
        ctx.progress(Progress::new("Making its preview").with_items(1, Some(1)));
        attach(ctx, &mut *writer, frame, 0, PREVIEW, true)?;
        writer.finish()
    })();
    let dataset = abandoned(&mut *writer, written)?;
    Ok(CaptureOutput::of(&dataset, 0))
}

/// A burst being written: its dataset, once its first frame has begun it.
struct Burst<'c, 'a> {
    ctx: &'c Context<'a>,
    settings: &'c CaptureSettings,
    planned: u64,
    writer: Option<Box<dyn DatasetWriter + 'a>>,
    shape: Option<FrameShape>,
    missing: u64,
}

impl Burst<'_, '_> {
    /// Writes `frame`, the next: the first begins the dataset, and gets its preview and
    /// the thumbnail.
    fn write(&mut self, frame: &Frame) -> Result<()> {
        let index = self.writer.as_ref().map_or(0, |w| w.written());
        let place = Place::burst(u32::try_from(index).unwrap_or(u32::MAX));
        let record = self.ctx.record(frame, place)?;
        let writer = match &mut self.writer {
            Some(writer) => {
                self.missing += frame.meta().dropped_before;
                writer
            }
            None => {
                let spec = spec(
                    DatasetKind::Burst,
                    self.settings,
                    frame,
                    &record,
                    self.planned,
                );
                self.shape = spec.shape;
                self.writer.insert(self.ctx.begin(spec)?)
            }
        };
        writer.write(frame, record)?;
        if index == 0 {
            attach(self.ctx, &mut **writer, frame, 0, &preview_name(0), true)?;
        }
        let done = index + 1;
        let said = format!("Took {done} of {} frames", self.planned);
        (self.ctx).progress(Progress::new(said).with_items(done, Some(self.planned)));
        Ok(())
    }

    /// Each frame's preview but the first's, from its pixels read back from the store.
    fn previews(&mut self) -> Result<()> {
        let (Some(writer), Some(shape)) = (&mut self.writer, &self.shape) else {
            return Ok(());
        };
        let written = writer.written();
        if written < 2 {
            return Ok(());
        }
        let reader = self.ctx.store().read(writer.id())?;
        for index in 1..written {
            self.ctx.check()?;
            let said = format!("Making the previews: {} of {written}", index + 1);
            (self.ctx).progress(Progress::new(said).with_items(index + 1, Some(written)));
            let frame = Packed::new(shape, reader.pixels(index)?)?;
            attach(
                self.ctx,
                &mut **writer,
                &frame,
                index,
                &preview_name(index),
                false,
            )?;
        }
        Ok(())
    }

    /// The burst finished, complete.
    fn finish(&mut self) -> Result<Dataset> {
        match &mut self.writer {
            Some(writer) => writer.finish(),
            None => Err(Error::internal("a burst finished with no frame")),
        }
    }

    /// The burst stopped by `e`: incomplete, with every frame written, if it has begun.
    fn abandon(&mut self, e: &Error) {
        if let Some(writer) = &mut self.writer {
            let _ = writer.abandon(&e.to_string());
        }
    }
}

/// The burst's frames, snapped one after another while the stream is off.
fn snapped(ctx: &Context, burst: &mut Burst<'_, '_>, wait: Duration) -> Result<()> {
    for _ in 0..burst.planned {
        ctx.check()?;
        burst.write(&ctx.snap(wait)?)?;
    }
    Ok(())
}

/// Reads `planned` frames from `frames`, those exposed from `since` on, each copied out of
/// the camera's pool, into `send`, until it has them all, or `stop`; then the error that
/// ended it, if one did. A wait for a frame gives up after `wait`.
fn read(
    frames: Lossless,
    since: MonoTime,
    planned: u64,
    wait: Duration,
    stop: &Cancel,
    send: SyncSender<Result<Frame>>,
) {
    let mut sent = 0;
    while sent < planned {
        let frame = match frames.recv(wait, stop) {
            Ok(frame) if frame.meta().exposure_start.mono < since => continue,
            Ok(frame) => copied(&frame),
            Err(e) => Err(e.context("waiting for the burst's next frame")),
        };
        let failed = frame.is_err();
        if send.send(frame).is_err() || failed {
            return;
        }
        sent += 1;
    }
}

/// A dataset of `kind` for frames like `frame`, as `settings` name it, its pixel size from
/// `record`'s objective, planned to hold `planned` frames.
fn spec(
    kind: DatasetKind,
    settings: &CaptureSettings,
    frame: &Frame,
    record: &FrameRecord,
    planned: u64,
) -> DatasetSpec {
    let name = match settings.name.is_empty() {
        true => named(kind, frame.meta().exposure_start.utc),
        false => settings.name.clone(),
    };
    let mut spec = DatasetSpec::new(name, kind).with_shape(FrameShape::of(frame.layout()));
    spec.planned = Some(planned);
    spec.pixel_size = pixel_size(record, frame);
    spec.metadata = serde_json::json!({ "settings": settings });
    spec
}

/// A dataset's name by when its first frame was taken: `Capture 2026-12-23 22:05:09 UTC`.
fn named(kind: DatasetKind, at: UtcTime) -> String {
    let what = match kind {
        DatasetKind::Burst => "Burst",
        _ => "Capture",
    };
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

/// The name of frame `index`'s preview in a burst: `preview-0007.jpg`.
fn preview_name(index: u64) -> String {
    format!("preview-{index:04}.jpg")
}

/// Attaches `frame`'s preview, as frame `index`'s, named `name`, and the dataset's
/// thumbnail too if `thumbnail`. A frame that can't be shown keeps none, and the log says
/// why: its pixels are what matter.
fn attach(
    ctx: &Context,
    writer: &mut dyn DatasetWriter,
    frame: &impl PixelView,
    index: u64,
    name: &str,
    thumbnail: bool,
) -> Result<()> {
    let made = match thumbnail {
        true => preview::pictures(frame).map(|p| (p.preview, Some(p.thumbnail))),
        false => preview::preview(frame).map(|p| (p, None)),
    };
    let (jpeg, small) = match made {
        Ok(made) => made,
        Err(e) => {
            ctx.warn(format!("frame {index} has no preview: {}", e.message()));
            return Ok(());
        }
    };
    let mut artifact = NewArtifact::new(name, ArtifactKind::Preview, "image/jpeg");
    artifact.frame = Some(index);
    artifact.summary = format!("Frame {index}, at its full size");
    writer.attach(artifact, &jpeg)?;
    if let Some(small) = small {
        writer.attach(NewArtifact::thumbnail_jpeg(), &small)?;
    }
    Ok(())
}

/// `written`, or, if it failed, the dataset abandoned for its error, and the error.
fn abandoned(writer: &mut dyn DatasetWriter, written: Result<Dataset>) -> Result<Dataset> {
    written.inspect_err(|e| {
        let _ = writer.abandon(&e.to_string());
    })
}

/// How long to wait for a frame from `camera`: two of its frame times, and [`SLACK`].
fn patience(camera: &dyn Camera) -> Result<Duration> {
    let frame_time = camera.capabilities().frame_time(&camera.config())?;
    Ok(frame_time.saturating_mul(2).saturating_add(SLACK))
}

/// `result`, of a wait of the acquisition's given the job's cancel: if the cancel ended it,
/// the job's error, saying why, and the run is told.
fn waited<T>(ctx: &Context, result: Result<T>) -> Result<T> {
    match result {
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(ctx.check().err().unwrap_or(e)),
        result => result,
    }
}

/// A flash under way, for a capture.
struct Flash {
    lights: Arc<dyn Illumination>,
    channel: String,
    level: f64,
    /// When it was asked for.
    from: MonoTime,
    /// How long it lasts.
    duration: Duration,
}

impl Flash {
    /// The flash `settings` asks for, started: long enough to light the first frame
    /// `camera` exposes from now, whole. Refused, before it starts, as
    /// [`ErrorKind::NotFound`] with no light, and as [`ErrorKind::InvalidArgument`] for a
    /// channel there isn't, or that doesn't flash, or whose flashes are too short.
    fn start(ctx: &Context, camera: &dyn Camera, settings: &CaptureSettings) -> Result<Flash> {
        let lights = ctx.illumination().map_err(|e| e.context("flash"))?.clone();
        let channels = lights.capabilities().channels;
        let names: Vec<&str> = channels.iter().map(|c| c.name.as_str()).collect();
        let channel = match settings.flash_channel.as_str() {
            "" => channels
                .iter()
                .find(|c| c.flash_ms.is_some())
                .ok_or_else(|| {
                    Error::invalid_argument(format!(
                        "flash: none of the light's channels flashes: {}",
                        names.join(", ")
                    ))
                })?,
            wanted => channels.iter().find(|c| c.name == wanted).ok_or_else(|| {
                Error::invalid_argument(format!(
                    "flash_channel: the light has no channel {wanted:?}, only {}",
                    names.join(", ")
                ))
            })?,
        };
        let span = channel.flash_ms.ok_or_else(|| {
            Error::invalid_argument(format!(
                "flash_channel: the light's channel {:?} doesn't flash",
                channel.name
            ))
        })?;
        let config = camera.config();
        let frame_time = camera.capabilities().frame_time(&config)?;
        let needed = frame_time.saturating_mul(2).saturating_add(config.exposure);
        // Up to the shortest the channel gives, rounded up to the nanosecond.
        let shortest = Duration::from_nanos((span.min * 1e6).ceil() as u64);
        let duration = needed.max(shortest);
        let ms = duration.as_secs_f64() * 1e3;
        if ms > span.max {
            return Err(Error::invalid_argument(format!(
                "flash: the camera's frame needs a flash of {ms:.1} ms, and {:?} flashes for \
                 at most {} ms",
                channel.name, span.max
            )));
        }
        let level = if channel.dimmable {
            settings.flash_level
        } else {
            1.0
        };
        let from = ctx.now();
        (lights.flash(&channel.name, level, duration))
            .map_err(|e| e.context(format!("flashing {:?}", channel.name)))?;
        Ok(Flash {
            lights,
            channel: channel.name.clone(),
            level,
            from,
            duration,
        })
    }

    /// Whether it lit `frame` whole, from its exposure's start to its last row's end:
    /// [`ErrorKind::Hardware`] if not.
    fn lit(&self, frame: &Frame) -> Result<()> {
        let meta = frame.meta();
        let rows = frame.layout().height.saturating_sub(1);
        let rolling = meta.line_time.unwrap_or_default().saturating_mul(rows);
        let end = meta.exposure_end.saturating_add(rolling);
        let until = self.from.saturating_add(self.duration);
        if meta.exposure_start.mono >= self.from && end <= until {
            return Ok(());
        }
        let ms = |t: MonoTime| t.as_duration().as_secs_f64() * 1e3;
        Err(Error::hardware(format!(
            "the flash of {:?} lit {:.1} ms to {:.1} ms, and the frame was exposed from \
             {:.1} ms to {:.1} ms: not all of it was lit",
            self.channel,
            ms(self.from),
            ms(until),
            ms(meta.exposure_start.mono),
            ms(end)
        )))
    }

    /// Marks its channel in `record` as flashed, at its level.
    fn mark(&self, record: &mut FrameRecord) {
        let lit = LightRecord {
            device: None,
            name: self.channel.clone(),
            on: true,
            level: self.level,
            flash: true,
        };
        match record
            .illumination
            .iter_mut()
            .find(|l| l.name == self.channel)
        {
            Some(light) => {
                *light = LightRecord {
                    device: light.device,
                    ..lit
                }
            }
            None => record.illumination.push(lit),
        }
    }

    /// Waits for it to end, unless the job is cancelled: the light is as it was before the
    /// run ends. A flash that doesn't end is said to the log.
    fn end(&self, ctx: &Context) {
        let left = (self.from.saturating_add(self.duration)).saturating_since(ctx.now());
        match self.lights.wait(left.saturating_add(SLACK), ctx.cancel()) {
            Err(e) if e.kind() != ErrorKind::Cancelled => {
                ctx.warn(format!("the flash of {:?} didn't end: {e}", self.channel));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::HostAllocator;
    use tetera_ext_api::core::{
        Clock, FrameLayout, FramePool, ManualClock, PixelFormat, Timestamp,
    };
    use tetera_ext_api::hal::fake::illumination::FakeIllumination;

    /// `n` ms after the clock's start.
    fn at(n: u64) -> MonoTime {
        MonoTime::from_duration(Duration::from_millis(n))
    }

    /// A flash of `transmitted` at 0.7, from `from` ms for `lasting` ms.
    fn flash(from: u64, lasting: u64) -> Flash {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        Flash {
            lights: Arc::new(FakeIllumination::new(clock)),
            channel: "transmitted".to_owned(),
            level: 0.7,
            from: at(from),
            duration: Duration::from_millis(lasting),
        }
    }

    /// A frame 64 rows down, its first row exposed from `start` ms for `exposure` ms, each
    /// row after `line_time` later.
    fn exposed(start: u64, exposure: u64, line_time: Option<Duration>) -> Frame {
        let layout = FrameLayout::new(PixelFormat::Mono8, 64, 64).unwrap();
        let mut frame = (FramePool::new(layout, 1, &HostAllocator).unwrap())
            .take()
            .unwrap();
        let meta = frame.meta_mut();
        meta.exposure_start = Timestamp {
            mono: at(start),
            utc: UtcTime::UNIX_EPOCH,
        };
        meta.exposure_end = at(start + exposure);
        meta.exposure = Duration::from_millis(exposure);
        meta.line_time = line_time;
        frame.freeze()
    }

    #[test]
    fn a_flash_lights_a_frame_only_if_it_lasts_its_whole_exposure_every_row_of_it() {
        // From 10 ms to 70 ms.
        let flash = flash(10, 60);
        flash.lit(&exposed(10, 60, None)).unwrap();
        flash.lit(&exposed(20, 30, None)).unwrap();
        for (frame, said) in [
            (exposed(5, 20, None), "began before it"),
            (exposed(40, 31, None), "ended after it"),
            // 63 rows of 0.4 ms each after the first's end, at 50 ms: 75.2 ms.
            (
                exposed(20, 30, Some(Duration::from_micros(400))),
                "a rolling shutter's",
            ),
        ] {
            let e = flash.lit(&frame).expect_err(said);
            assert_eq!(e.kind(), ErrorKind::Hardware, "{said}: {e}");
            assert!(e.message().contains("not all of it was lit"), "{said}: {e}");
        }
        // 63 rows of 0.3 ms: 68.9 ms.
        flash
            .lit(&exposed(20, 30, Some(Duration::from_micros(300))))
            .unwrap();
    }

    #[test]
    fn a_flashed_channel_is_marked_at_the_flashs_level_and_the_others_are_left_alone() {
        let light = |name: &str, on, level| LightRecord {
            device: None,
            name: name.to_owned(),
            on,
            level,
            flash: false,
        };
        let mut record = FrameRecord {
            illumination: vec![
                light("transmitted", false, 0.2),
                light("reflected", true, 1.0),
            ],
            ..FrameRecord::default()
        };
        flash(0, 10).mark(&mut record);
        let lit = LightRecord {
            on: true,
            level: 0.7,
            flash: true,
            ..light("transmitted", false, 0.0)
        };
        assert_eq!(
            record.illumination,
            [lit.clone(), light("reflected", true, 1.0)]
        );
        // A light the record left out is put in.
        let mut bare = FrameRecord::default();
        flash(0, 10).mark(&mut bare);
        assert_eq!(bare.illumination, [lit]);
    }

    #[test]
    fn a_dataset_is_named_by_its_time_to_the_second_in_utc() {
        let at: UtcTime = "2026-12-23T22:05:09.25Z".parse().unwrap();
        assert_eq!(
            named(DatasetKind::Capture, at),
            "Capture 2026-12-23 22:05:09 UTC"
        );
        let on_the_second: UtcTime = "2026-12-23T22:05:09Z".parse().unwrap();
        assert_eq!(
            named(DatasetKind::Burst, on_the_second),
            "Burst 2026-12-23 22:05:09 UTC"
        );
        tetera_ext_api::data::name::check_dataset_name(&named(DatasetKind::Burst, at)).unwrap();
    }

    #[test]
    fn a_burst_numbers_its_previews_to_sort_and_the_output_says_what_it_was() {
        assert_eq!(preview_name(7), "preview-0007.jpg");
        assert_eq!(preview_name(999), "preview-0999.jpg");
        let output = |kind, frames, missing| CaptureOutput {
            dataset: Id::new(),
            kind,
            frames,
            missing,
            downloads: Vec::new(),
        };
        assert_eq!(
            output(DatasetKind::Capture, 1, 0).summary(),
            "Captured a frame"
        );
        assert_eq!(
            output(DatasetKind::Burst, 10, 0).summary(),
            "Captured a burst of 10 frames"
        );
        assert_eq!(
            output(DatasetKind::Burst, 10, 3).summary(),
            "Captured a burst of 10 frames; the camera lost 3 between them"
        );
    }
}
