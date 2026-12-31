//! A Python workflow's calls to the instrument (P2.12b, ADR-0030): each answered with the
//! run's own [`Context`], as a Rust workflow's calls are, while its worker waits.
//!
//! - **The devices are lent** to an extension whose manifest names the `instrument`
//!   permission: `state`, `move`, `light`, `camera` and `snap` are refused without it.
//! - **Once the job is cancelled,** every call but `release` answers `cancelled`, with the
//!   job's reason, and the run is told: a workflow that then says all is well counts as
//!   cancelled. A move under way when the cancel comes is halted, and waited for.
//! - **A call that works the instrument,** a move, a light, the camera's settings or a snap
//!   that exposes, takes the instrument lock first: at once for a workflow that holds it for
//!   its whole run, as most do, and waiting for it for one that opts out. Reading the
//!   preview's stream takes none.
//! - **A frame is lent** in a mapping of its own, made for it and never used again, so that
//!   what the workflow keeps of its samples stays as it was after it is released. The host
//!   keeps a copy, out of the camera's pool, and what the instrument was as it was taken, until
//!   it is released or the run ends: at most [`MAX_FRAMES`] at once.
//! - **A dataset** is said by `dataset`, begun by its first `add`, and ended by `finish`; one
//!   the run leaves open is finished if the run succeeds, and abandoned, kept incomplete, if
//!   it fails ([`Calls::end`]).
//! - **An artifact in parts** (ADR-0047) is begun by `attach_parts`, of the dataset being
//!   written, which it begins if no frame has yet; written a part at a time by `part`; and
//!   ended by `finish_parts` or `abandon_parts`. One the run leaves open is abandoned as it
//!   ends, before its dataset. `parts_of` and `read_part` read the parts of any dataset of the
//!   store. A part's bytes cross in base64, at most [`MAX_PART`], so that a message holds
//!   them.
//!
//! The calls and their answers are those of the SDK's `tetera_ext.instrument`.

use crate::channel::Message;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value as Json, json};
use std::collections::BTreeMap;
use std::time::Duration;
use tetera_core::frame::HostAllocator;
use tetera_core::{
    Cancel, Error, ErrorKind, Frame, FrameLayout, FramePool, Id, PixelFormat, PixelView, Result,
    StagePos, Um,
};
use tetera_ext_api::data::name::same_name;
use tetera_ext_api::data::record::{Plane, Site, TimePoint};
use tetera_ext_api::data::{
    ArtifactKind, Dataset, DatasetKind, DatasetReader, DatasetSpec, DatasetWriter, FrameRecord,
    FrameShape, NewArtifact, Parts, PartsWriter, Place,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::{Axis, Stage, StageCapabilities, StageReading};
use tetera_ext_api::job::{JobResult, Progress};
use tetera_ext_api::workflow::Context;
use tetera_node_api::{Channels, Raster, RasterKind, SampleType};
use tetera_shm::Mapping;

/// The most frames lent to a run at once, as the SDK says.
pub(crate) const MAX_FRAMES: usize = 8;

/// The most bytes of a part, or of an artifact's own, that cross in one call, as the SDK
/// says: 8 MiB, which a message of at most 16 MiB holds once in base64.
pub(crate) const MAX_PART: usize = 8 << 20;

/// The most parts `parts_of` lists in one call.
const MAX_LISTED: usize = 10_000;

/// How long a move is waited for, by the stage's clock: longer than any move across a
/// stage's travel takes, as the stage's Thing waits.
const MOTION_WAIT: Duration = Duration::from_secs(600);

/// How long a halt is waited for, by the stage's clock.
const HALT_WAIT: Duration = Duration::from_secs(30);

/// How long a call that works the instrument waits for its lock, for a workflow that doesn't
/// hold it for its whole run.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// How long a wait for a frame allows beyond two of the camera's frame times, for a loaded
/// machine, as `capture` allows.
const SLACK: Duration = Duration::from_secs(10);

/// The calls that use the devices, which the `instrument` permission lends.
const DEVICES: [&str; 5] = ["state", "move", "light", "camera", "snap"];

/// A frame lent to the workflow.
struct Lent {
    /// A copy of the camera's, out of its pool.
    frame: Frame,
    /// What the instrument was as it was taken.
    record: FrameRecord,
    /// Its samples, for the worker, which held until it is released.
    _mapping: Mapping,
}

/// A run's calls to the instrument: the frames lent, the artifacts in parts and the dataset
/// being written.
pub(crate) struct Calls<'c, 'a> {
    /// The run's context.
    ctx: &'c Context<'a>,
    /// Whether the extension's manifest names the `instrument` permission.
    lent: bool,
    /// The frames lent, by number.
    frames: BTreeMap<u64, Lent>,
    /// The next frame's number.
    next: u64,
    /// The artifacts in parts being written, by number: before the dataset's writer, so that
    /// each dropped is abandoned while its dataset is still being written.
    parts: BTreeMap<u64, Box<dyn PartsWriter + 'a>>,
    /// The next artifact in parts' number.
    next_parts: u64,
    /// The next dataset, as `dataset` said it, until its first frame begins it.
    said: Option<DatasetSpec>,
    /// The dataset being written.
    writer: Option<Box<dyn DatasetWriter + 'a>>,
}

impl<'c, 'a> Calls<'c, 'a> {
    /// The calls of a run with `ctx`, the devices lent if `lent`.
    pub(crate) fn new(ctx: &'c Context<'a>, lent: bool) -> Self {
        Self {
            ctx,
            lent,
            frames: BTreeMap::new(),
            next: 1,
            parts: BTreeMap::new(),
            next_parts: 1,
            said: None,
            writer: None,
        }
    }

    /// The host's answer to the worker's `question`, a call to the instrument: a value, or the
    /// error the workflow raises.
    pub(crate) fn answer(&mut self, question: &Message) -> Result<Json> {
        if question.kind != "instrument" {
            return Err(Error::invalid_argument(format!(
                "the host answers no `{}` during `work`",
                question.kind
            )));
        }
        let mut fields = question.fields.clone();
        let Some(Json::String(call)) = fields.remove("call") else {
            return Err(Error::invalid_argument(
                "a call to the instrument names what it calls, as `call`",
            ));
        };
        let fields = Json::Object(fields);
        // Freed even once the run is cancelled.
        if call == "release" {
            return self.release(&parse(&call, fields)?);
        }
        if DEVICES.contains(&call.as_str()) && !self.lent {
            return Err(Error::invalid_argument(
                "the instrument isn't lent: the manifest doesn't name the `instrument` \
                 permission",
            ));
        }
        self.ctx.check()?;
        let answered = match call.as_str() {
            "state" => parse::<Nothing>(&call, fields).and_then(|_| self.state()),
            "move" => parse(&call, fields).and_then(|asked| self.move_stage(asked)),
            "light" => parse(&call, fields).and_then(|asked| self.light(asked)),
            "camera" => parse(&call, fields).and_then(|asked| self.camera(asked)),
            "snap" => parse::<Nothing>(&call, fields).and_then(|_| self.snap()),
            "dataset" => parse(&call, fields).and_then(|asked| self.dataset(asked)),
            "add" => parse(&call, fields).and_then(|asked| self.add(asked)),
            "finish" => parse::<Nothing>(&call, fields).and_then(|_| self.finish()),
            "attach_parts" => parse(&call, fields).and_then(|asked| self.attach_parts(asked)),
            "part" => parse(&call, fields).and_then(|asked| self.part(&asked)),
            "finish_parts" => parse(&call, fields).and_then(|asked| self.finish_parts(&asked)),
            "abandon_parts" => parse(&call, fields).and_then(|asked| self.abandon_parts(&asked)),
            "parts_of" => parse(&call, fields).and_then(|asked| self.parts_of(&asked)),
            "read_part" => parse(&call, fields).and_then(|asked| self.read_part(&asked)),
            "progress" => parse(&call, fields).map(|asked| self.progress(asked)),
            "log" => parse(&call, fields).map(|asked| self.log(asked)),
            "sleep" => parse(&call, fields).and_then(|asked| self.sleep(&asked)),
            "check" => parse::<Nothing>(&call, fields).map(|_| Json::Null),
            other => Err(Error::invalid_argument(format!(
                "the instrument has no call `{other}`"
            ))),
        };
        match answered {
            // A wait the cancel ended: the job's error, saying why, and the run is told.
            Err(e) if e.kind() == ErrorKind::Cancelled => Err(self.ctx.check().err().unwrap_or(e)),
            answered => answered,
        }
    }

    /// Ends the calls of a run that `ran` so: the frames go, an artifact in parts left open is
    /// abandoned, and then a dataset left open is finished if it succeeded, or abandoned if it
    /// failed, saying why. A dataset that can't be finished fails a run that succeeded.
    pub(crate) fn end(mut self, ran: Result<JobResult>) -> Result<JobResult> {
        self.frames.clear();
        for (_, mut parts) in std::mem::take(&mut self.parts) {
            if let Err(abandoning) = parts.abandon() {
                tracing::warn!(
                    target: "tetera_ext_python",
                    workflow = %self.ctx.workflow(),
                    "an artifact in parts the run left open wasn't abandoned: {abandoning}"
                );
            }
        }
        let Some(mut writer) = self.writer.take() else {
            return ran;
        };
        match ran {
            Ok(result) => writer
                .finish()
                .map(|_| result)
                .map_err(|e| e.context("finishing the dataset the run left open")),
            Err(e) => {
                if let Err(abandoning) = writer.abandon(&e.to_string()) {
                    tracing::warn!(
                        target: "tetera_ext_python",
                        workflow = %self.ctx.workflow(),
                        "the dataset the run left open wasn't abandoned: {abandoning}"
                    );
                }
                Err(e)
            }
        }
    }

    /// How the instrument is: each device it has, and none for each it hasn't.
    fn state(&self) -> Result<Json> {
        let stage = self.ctx.stage().ok();
        let position = match stage {
            Some(stage) => position(&stage.reading()?.position),
            None => Json::Null,
        };
        let travel = stage.map_or(Json::Null, |stage| travel(&stage.capabilities()));
        let camera = self.ctx.camera().ok().map_or(Json::Null, |c| camera(&**c));
        let mut lights = Vec::new();
        if let Ok(illumination) = self.ctx.illumination() {
            for channel in illumination.capabilities().channels {
                let state = illumination.state(&channel.name)?;
                lights.push(light(&channel.name, state.on, state.level));
            }
        }
        let objective = match self.ctx.objective() {
            Ok(turret) => (turret.reading()?.objective).map_or(
                Json::Null,
                |o| json!({ "name": o.name, "magnification": o.magnification }),
            ),
            Err(_) => Json::Null,
        };
        Ok(json!({
            "position": position,
            "travel": travel,
            "camera": camera,
            "lights": lights,
            "objective": objective,
        }))
    }

    /// Moves the stage as `asked`, and waits until it is still: where it is then.
    fn move_stage(&self, asked: Move) -> Result<Json> {
        let stage = self.ctx.stage()?;
        let _held = self.ctx.hold(LOCK_WAIT)?;
        match (asked.to, asked.by) {
            (Some(to), None) => {
                let at = stage.reading()?.position;
                let target = StagePos::new(
                    Um(to.x.unwrap_or(at.x.0)),
                    Um(to.y.unwrap_or(at.y.0)),
                    Um(to.z.unwrap_or(at.z.0)),
                );
                stage.move_to(target, None)?;
            }
            (None, Some(by)) => {
                let delta = StagePos::new(
                    Um(by.x.unwrap_or(0.0)),
                    Um(by.y.unwrap_or(0.0)),
                    Um(by.z.unwrap_or(0.0)),
                );
                stage.move_by(delta, None)?;
            }
            _ => {
                return Err(Error::invalid_argument(
                    "a move goes `to` a place or `by` a distance: one of the two",
                ));
            }
        }
        let still = until_still(&**stage, self.ctx.cancel())?;
        Ok(position(&still.position))
    }

    /// Sets light `channel` as `asked`: how it is then.
    fn light(&self, asked: LightCall) -> Result<Json> {
        let illumination = self.ctx.illumination()?;
        let names: Vec<String> = (illumination.capabilities().channels.into_iter())
            .map(|channel| channel.name)
            .collect();
        if !names.contains(&asked.channel) {
            return Err(Error::not_found(format!(
                "there is no light `{}`: there are {}",
                asked.channel,
                listed(&names)
            )));
        }
        let _held = self.ctx.hold(LOCK_WAIT)?;
        let mut state = illumination.state(&asked.channel)?;
        state.on = asked.on.unwrap_or(state.on);
        state.level = asked.level.unwrap_or(state.level);
        illumination.set(&asked.channel, state)?;
        let now = illumination.state(&asked.channel)?;
        Ok(light(&asked.channel, now.on, now.level))
    }

    /// Sets the camera's exposure and gain as `asked`: how it is then.
    fn camera(&self, asked: CameraCall) -> Result<Json> {
        let camera_ = self.ctx.camera()?;
        let _held = self.ctx.hold(LOCK_WAIT)?;
        let mut config = camera_.config();
        if let Some(ms) = asked.exposure_ms {
            config.exposure = Duration::try_from_secs_f64(ms / 1e3)
                .map_err(|_| Error::invalid_argument(format!("{ms} ms isn't an exposure")))?;
        }
        if let Some(gain) = asked.gain {
            if camera_.capabilities().gain.is_none() {
                return Err(Error::invalid_argument("the camera has no gain"));
            }
            config.gain = Some(gain);
        }
        camera_.configure(&config)?;
        Ok(camera(&**camera_))
    }

    /// Takes a frame, and lends it: the stream's next, if the camera streams for the preview,
    /// or one it exposes now.
    fn snap(&mut self) -> Result<Json> {
        if self.frames.len() >= MAX_FRAMES {
            return Err(Error::busy(format!(
                "{MAX_FRAMES} frames are lent already: release one before taking another"
            )));
        }
        let camera = self.ctx.camera()?;
        let patience = patience(&**camera)?;
        let taken = if camera.is_streaming() {
            self.ctx.latest_frame(self.ctx.now(), patience)?
        } else {
            let _held = self.ctx.hold(LOCK_WAIT)?;
            self.ctx.snap(patience)?
        };
        let raster = raster(taken.layout())?;
        let record = self.ctx.record(&taken, Place::default())?;
        let frame = copied(&taken)?;
        // The camera's buffer goes back to its pool.
        drop(taken);
        let layout = *frame.layout();
        let mut mapping = Mapping::create(layout.plane_bytes())?;
        mapping.write(0, frame.plane(0))?;
        let number = self.next;
        self.next += 1;
        let answer = json!({
            "frame": number,
            "value": {
                "kind": "raster",
                "raster": raster,
                "mapping": { "name": mapping.name(), "length": mapping.bytes() },
                "offset": 0,
                "pitch": layout.stride,
            },
            "exposure_ms": ms(frame.meta().exposure),
            "gain": frame.meta().gain,
            "position": record.stage.as_ref().map_or(Json::Null, position),
        });
        let lent = Lent {
            frame,
            record,
            _mapping: mapping,
        };
        self.frames.insert(number, lent);
        Ok(answer)
    }

    /// Lets frame `asked` go.
    fn release(&mut self, asked: &Release) -> Result<Json> {
        match self.frames.remove(&asked.frame) {
            Some(_) => Ok(Json::Null),
            None => Err(Error::not_found(format!(
                "frame {} isn't lent: it was released, or never taken",
                asked.frame
            ))),
        }
    }

    /// Says what the run's next dataset is, as `asked`.
    fn dataset(&mut self, asked: DatasetCall) -> Result<Json> {
        if let Some(open) = &self.writer {
            return Err(Error::invalid_argument(format!(
                "a dataset is being written, of {} frames so far: finish it before the next",
                open.written()
            )));
        }
        let mut spec = DatasetSpec::new(asked.name, asked.kind);
        spec.planned = asked.planned;
        spec.metadata = asked.metadata;
        spec.check()?;
        self.said = Some(spec);
        Ok(Json::Null)
    }

    /// Writes frame `asked` to the dataset, beginning it if this is its first: the frame's
    /// number in it.
    fn add(&mut self, asked: AddCall) -> Result<Json> {
        let Some(lent) = self.frames.get(&asked.frame) else {
            return Err(Error::not_found(format!(
                "frame {} isn't lent: it was released, or never taken",
                asked.frame
            )));
        };
        let mut record = lent.record.clone();
        record.name = asked.name;
        record.place = asked
            .place
            .map(ToldPlace::place)
            .transpose()?
            .unwrap_or_default();
        if self.writer.is_none() {
            let Some(mut spec) = self.said.take() else {
                return Err(Error::invalid_argument(
                    "there is no dataset to add a frame to: say one with `dataset` first",
                ));
            };
            spec.shape = Some(FrameShape::of(lent.frame.layout()));
            spec.pixel_size = pixel_size(&record, &lent.frame);
            self.writer = Some(self.ctx.begin(spec)?);
        }
        let Some(writer) = self.writer.as_mut() else {
            unreachable!("the dataset was begun above");
        };
        writer.write(&lent.frame, record).map(Json::from)
    }

    /// Finishes the dataset: its ID, and how many frames it holds.
    fn finish(&mut self) -> Result<Json> {
        let Some(mut writer) = self.writer.take() else {
            return Err(Error::invalid_argument(
                "there is no dataset to finish: its first frame begins one",
            ));
        };
        let dataset = writer.finish()?;
        Ok(json!({ "id": dataset.id, "frames": dataset.frames }))
    }

    /// Begins artifact `asked` in parts, of the dataset being written, which it begins as
    /// `dataset` said it if no frame has yet: the artifact's number, to write its parts by. A
    /// dataset begun so holds no frames.
    fn attach_parts(&mut self, asked: AttachPartsCall) -> Result<Json> {
        if self.writer.is_none() {
            let Some(spec) = self.said.take() else {
                return Err(Error::invalid_argument(
                    "there is no dataset to attach an artifact to: say one with `dataset` first",
                ));
            };
            self.writer = Some(self.ctx.begin(spec)?);
        }
        let Some(writer) = self.writer.as_mut() else {
            unreachable!("the dataset was begun above");
        };
        let mut artifact = NewArtifact::new(asked.name, asked.kind, asked.media_type);
        artifact.frame = asked.frame;
        artifact.summary = asked.summary.unwrap_or_default();
        let parts = writer.attach_parts(artifact)?;
        let number = self.next_parts;
        self.next_parts += 1;
        self.parts.insert(number, parts);
        Ok(json!({ "parts": number }))
    }

    /// Writes part `asked` of an artifact in parts.
    fn part(&mut self, asked: &PartCall) -> Result<Json> {
        let bytes = decoded(&asked.data, &format!("part {:?}", asked.name))?;
        self.parting(asked.parts)?.part(&asked.name, &bytes)?;
        Ok(Json::Null)
    }

    /// Finishes artifact in parts `asked`, its own bytes given: what it is. One that doesn't
    /// finish is still being written, to finish again or abandon.
    fn finish_parts(&mut self, asked: &FinishPartsCall) -> Result<Json> {
        let bytes = decoded(&asked.data, "the artifact's own bytes")?;
        let finished = self.parting(asked.parts)?.finish(&bytes)?;
        self.parts.remove(&asked.parts);
        Ok(json!({
            "id": finished.artifact.id,
            "dataset": finished.artifact.dataset,
            "name": finished.artifact.name,
            "folder": finished.folder,
            "count": finished.count,
            "bytes": finished.bytes,
        }))
    }

    /// Abandons artifact in parts `asked`: nothing of it is kept.
    fn abandon_parts(&mut self, asked: &AbandonPartsCall) -> Result<Json> {
        self.parting(asked.parts)?;
        let Some(mut parts) = self.parts.remove(&asked.parts) else {
            unreachable!("it is being written, as found above");
        };
        parts.abandon().map(|()| Json::Null)
    }

    /// The artifact in parts being written as `number`.
    fn parting(&mut self, number: u64) -> Result<&mut Box<dyn PartsWriter + 'a>> {
        self.parts.get_mut(&number).ok_or_else(|| {
            Error::not_found(format!(
                "artifact in parts {number} isn't being written: it finished, was abandoned, \
                 or was never begun"
            ))
        })
    }

    /// The parts of artifact `asked.artifact` of dataset `asked.dataset`, each its name and
    /// bytes, in the order they were written: at most [`MAX_LISTED`], from `asked.from`.
    fn parts_of(&self, asked: &PartsOfCall) -> Result<Json> {
        let (reader, parts) = self.parted(asked.dataset, &asked.artifact)?;
        let count = asked.count.unwrap_or(MAX_LISTED).min(MAX_LISTED);
        let listed = reader.artifact_parts(parts.artifact.id, asked.from, count)?;
        Ok(json!(listed))
    }

    /// Part `asked.name` of artifact `asked.artifact` of dataset `asked.dataset`: its bytes,
    /// in base64. One of more than [`MAX_PART`] is refused, saying so.
    fn read_part(&self, asked: &ReadPartCall) -> Result<Json> {
        let (reader, parts) = self.parted(asked.dataset, &asked.artifact)?;
        let bytes = reader.artifact_part(parts.artifact.id, &asked.name)?;
        if bytes.len() > MAX_PART {
            return Err(Error::invalid_argument(format!(
                "part {:?} is {} bytes, and a Python workflow reads one of at most {MAX_PART}: \
                 8 MiB",
                asked.name,
                bytes.len()
            )));
        }
        Ok(json!({ "data": BASE64.encode(bytes) }))
    }

    /// The store's dataset `id`, open, and its artifact in parts named `name`, whatever its
    /// case.
    fn parted(&self, id: Id<Dataset>, name: &str) -> Result<(Box<dyn DatasetReader>, Parts)> {
        let reader = self.ctx.store().read(id)?;
        let found = (reader.parts()?.into_iter()).find(|p| same_name(&p.artifact.name, name));
        let parts = found.ok_or_else(|| {
            Error::not_found(format!(
                "dataset {id} has no artifact in parts named {name:?}"
            ))
        })?;
        Ok((reader, parts))
    }

    /// Says how far the run has got, as `asked`.
    fn progress(&self, asked: ProgressCall) -> Json {
        let mut progress = Progress::new(asked.message);
        if let Some(fraction) = asked.fraction {
            progress = progress.with_fraction(fraction);
        }
        if let Some(items) = asked.items {
            progress = progress.with_items(items.done, items.of);
        }
        self.ctx.progress(progress);
        Json::Null
    }

    /// Logs `asked`'s message with the job.
    fn log(&self, asked: LogCall) -> Json {
        match asked.level {
            Level::Info => self.ctx.info(asked.message),
            Level::Warn => self.ctx.warn(asked.message),
        }
        Json::Null
    }

    /// Waits as `asked` on the job's clock, unless the run is cancelled first.
    fn sleep(&self, asked: &SleepCall) -> Result<Json> {
        let s = asked.seconds;
        let wait = Duration::try_from_secs_f64(s)
            .map_err(|_| Error::invalid_argument(format!("{s} s isn't a wait")))?;
        self.ctx.sleep(wait).map(|()| Json::Null)
    }
}

/// A call's fields, as `T`: [`ErrorKind::InvalidArgument`] saying what won't do if they
/// aren't one.
fn parse<T: DeserializeOwned>(call: &str, fields: Json) -> Result<T> {
    serde_json::from_value(fields)
        .map_err(|e| Error::invalid_argument(format!("a call to `{call}` won't do: {e}")))
}

/// The fields of a call that has none.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// `release`'s fields: the frame to let go.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    frame: u64,
}

/// `move`'s fields: where to, or how far, µm.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Move {
    #[serde(default)]
    to: Option<Axes>,
    #[serde(default)]
    by: Option<Axes>,
}

/// Each axis's place or distance, µm: none, for one left as it is.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Axes {
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    #[serde(default)]
    z: Option<f64>,
}

/// `light`'s fields: the channel, and what to change of it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LightCall {
    channel: String,
    #[serde(default)]
    on: Option<bool>,
    #[serde(default)]
    level: Option<f64>,
}

/// `camera`'s fields: what to change of it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraCall {
    #[serde(default)]
    exposure_ms: Option<f64>,
    #[serde(default)]
    gain: Option<f64>,
}

/// `dataset`'s fields: the next dataset's name, its kind, the frames planned, and what else
/// to keep with it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DatasetCall {
    name: String,
    kind: DatasetKind,
    #[serde(default)]
    planned: Option<u64>,
    #[serde(default)]
    metadata: Json,
}

/// `add`'s fields: the frame, its name, and its place.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AddCall {
    frame: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    place: Option<ToldPlace>,
}

/// A frame's place, as the SDK says it: offsets in µm and times in ms.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToldPlace {
    #[serde(default)]
    burst: Option<u32>,
    #[serde(default)]
    plane: Option<ToldPlane>,
    #[serde(default)]
    site: Option<Site>,
    #[serde(default)]
    point: Option<ToldPoint>,
}

/// A frame's plane in a stack, as the SDK says it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToldPlane {
    index: u32,
    offset_um: f64,
}

/// A frame's point in a sequence, as the SDK says it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToldPoint {
    index: u32,
    elapsed_ms: f64,
}

impl ToldPlace {
    /// The place it says.
    fn place(self) -> Result<Place> {
        let point = match self.point {
            None => None,
            Some(ToldPoint { index, elapsed_ms }) => Some(TimePoint {
                index,
                elapsed: Duration::try_from_secs_f64(elapsed_ms / 1e3).map_err(|_| {
                    Error::invalid_argument(format!("{elapsed_ms} ms isn't a time since"))
                })?,
            }),
        };
        Ok(Place {
            burst: self.burst,
            plane: (self.plane).map(|p| Plane {
                index: p.index,
                offset: Um(p.offset_um),
            }),
            site: self.site,
            point,
        })
    }
}

/// `attach_parts`' fields: what the artifact is.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachPartsCall {
    name: String,
    kind: ArtifactKind,
    media_type: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    frame: Option<u64>,
}

/// `part`'s fields: the artifact in parts, the part's name, and its bytes in base64.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartCall {
    parts: u64,
    name: String,
    data: String,
}

/// `finish_parts`' fields: the artifact in parts, and its own bytes in base64.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishPartsCall {
    parts: u64,
    data: String,
}

/// `abandon_parts`' fields: the artifact in parts.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AbandonPartsCall {
    parts: u64,
}

/// `parts_of`'s fields: the dataset, by ID; its artifact, by name; and from which part, at
/// most how many.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartsOfCall {
    dataset: Id<Dataset>,
    artifact: String,
    #[serde(default)]
    from: u64,
    #[serde(default)]
    count: Option<usize>,
}

/// `read_part`'s fields: the dataset, by ID; its artifact, by name; and the part, by name.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadPartCall {
    dataset: Id<Dataset>,
    artifact: String,
    name: String,
}

/// `data`, bytes in base64, of what `what` says: refused if they aren't base64, or are more
/// than [`MAX_PART`].
pub(crate) fn decoded(data: &str, what: &str) -> Result<Vec<u8>> {
    let bytes = (BASE64.decode(data))
        .map_err(|e| Error::invalid_argument(format!("{what} isn't given in base64: {e}")))?;
    if bytes.len() > MAX_PART {
        return Err(Error::invalid_argument(format!(
            "{what} is {} bytes, and a call gives at most {MAX_PART}: 8 MiB",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// `progress`'s fields.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgressCall {
    message: String,
    #[serde(default)]
    fraction: Option<f64>,
    #[serde(default)]
    items: Option<Items>,
}

/// Items done, of how many, if that is known.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Items {
    done: u64,
    #[serde(default)]
    of: Option<u64>,
}

/// `log`'s fields.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LogCall {
    message: String,
    level: Level,
}

/// How much a line of a workflow's log matters.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    /// What happened.
    Info,
    /// What went wrong, that the run worked around.
    Warn,
}

/// `sleep`'s fields.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SleepCall {
    seconds: f64,
}

/// Waits until `stage` is still: its reading then. Cancelled, it halts the stage, and waits
/// for that, as the stage's Thing does.
fn until_still(stage: &dyn Stage, cancel: &Cancel) -> Result<StageReading> {
    match stage.wait(MOTION_WAIT, cancel) {
        Err(e) if e.kind() == ErrorKind::Cancelled => {
            let halted =
                (stage.halt()).and_then(|()| stage.wait(HALT_WAIT, &Cancel::new()).map(drop));
            if let Err(halt) = halted {
                tracing::warn!(target: "tetera_ext_python", "the stage didn't halt: {halt}");
            }
            Err(e)
        }
        other => other,
    }
}

/// A position, as the SDK reads it: µm along each axis.
fn position(at: &StagePos) -> Json {
    json!({ "x": at.x.0, "y": at.y.0, "z": at.z.0 })
}

/// How far a stage goes along each axis: its least and its most, µm, or none for an axis it
/// hasn't.
fn travel(caps: &StageCapabilities) -> Json {
    let mut travel = Map::new();
    for axis in ["x", "y", "z"] {
        travel.insert(axis.to_owned(), Json::Null);
    }
    for axis in &caps.axes {
        let name = match axis.axis {
            Axis::X => "x",
            Axis::Y => "y",
            Axis::Z => "z",
        };
        travel.insert(name.to_owned(), json!([axis.travel.min, axis.travel.max]));
    }
    Json::Object(travel)
}

/// The camera as the SDK reads it: its exposure, its gain, and whether it streams.
fn camera(camera: &dyn Camera) -> Json {
    let config = camera.config();
    json!({
        "exposure_ms": ms(config.exposure),
        "gain": config.gain,
        "streaming": camera.is_streaming(),
    })
}

/// A light as the SDK reads it.
fn light(channel: &str, on: bool, level: f64) -> Json {
    json!({ "channel": channel, "on": on, "level": level })
}

/// `d`, in ms.
fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// `names`, as a list in words, or `none`.
fn listed(names: &[String]) -> String {
    if names.is_empty() {
        return "none".to_owned();
    }
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    quoted.join(", ")
}

/// How long a frame from `camera` is waited for: two of its frame times, and some slack.
fn patience(camera: &dyn Camera) -> Result<Duration> {
    let frame_time = camera.capabilities().frame_time(&camera.config())?;
    Ok(frame_time.saturating_mul(2).saturating_add(SLACK))
}

/// The raster a frame laid out as `layout` is lent as: a Bayer mosaic as a raw mosaic; grey,
/// RGB and RGBA as an image. Planes of floats, which no camera gives, aren't lent.
fn raster(layout: &FrameLayout) -> Result<Raster> {
    let image = |channels, sample| RasterKind::Image { channels, sample };
    let kind = match layout.format {
        PixelFormat::Bayer8 { pattern } => RasterKind::Raw {
            pattern,
            significant_bits: 8,
            sample: SampleType::U8,
        },
        PixelFormat::Bayer16 {
            pattern,
            significant_bits,
        } => RasterKind::Raw {
            pattern,
            significant_bits,
            sample: SampleType::U16,
        },
        PixelFormat::Mono8 => image(Channels::One, SampleType::U8),
        PixelFormat::Mono16 { .. } => image(Channels::One, SampleType::U16),
        PixelFormat::Rgb8 => image(Channels::Three, SampleType::U8),
        PixelFormat::Rgb16 => image(Channels::Three, SampleType::U16),
        PixelFormat::Rgba8 => image(Channels::Four, SampleType::U8),
        other => {
            return Err(Error::invalid_argument(format!(
                "the camera's frames are {other:?}, which a workflow can't be lent"
            )));
        }
    };
    Ok(Raster {
        kind,
        width: layout.width,
        height: layout.height,
    })
}

/// `frame`'s pixels and metadata in a buffer of their own, out of the pool it came from, so
/// that the camera's pool isn't held by the frames a workflow keeps. Ported from Tetera3's
/// `tetera_acquire::capture::copied`.
fn copied(frame: &Frame) -> Result<Frame> {
    let pool = FramePool::new(*frame.layout(), 1, &HostAllocator)?;
    let mut copy = pool.take()?;
    copy.data_mut().copy_from_slice(frame.data());
    *copy.meta_mut() = frame.meta().clone();
    // The pool goes once the copy is made; its one buffer is freed when the copy drops.
    Ok(copy.freeze())
}

/// A pixel's side at the sample: the objective's, binned as `frame` is, if both ways alike,
/// as `capture` reckons it.
fn pixel_size(record: &FrameRecord, frame: &Frame) -> Option<Um> {
    let Um(side) = record.objective.as_ref()?.pixel_size?;
    let binning = frame.meta().binning;
    (binning.x == binning.y && binning.x > 0).then(|| Um(side * f64::from(binning.x)))
}
