//! A library's workflows in the host's registry (ADR-0029, P2.12): each a proxy, a
//! [`Workflow`] beside the server's own, its descriptor the library's, its settings' check
//! and migrations and its run made across ABI 1.
//!
//! - **Its settings** are read and written by their schema, the library's, as settings
//!   given as a JSON Schema alone are: checked by the host against it, within the subset the
//!   host checks, and then by the library, by its own settings' check and the workflow's.
//!   Settings kept in an older version are migrated by the library's own migrations, in one
//!   call, as the host's settings ask the first of their steps; the steps after pass them on.
//! - **A run** is one call to `work`, on the job's thread. The library asks the host for
//!   each thing it does through `call`, which the host answers on the run's context, as a
//!   workflow in the server would do it. A device's calls, and the preview's frames, are
//!   refused unless its manifest names the `instrument` permission: the devices' capabilities
//!   are lent all the same, as they say what each is, and the camera's are answered again,
//!   as setting a vendor feature can change them (ADR-0038).
//! - **Its cancel** reaches the library as the job is cancelled, through `cancel`, from the
//!   thread that cancels it; and with the reply to each call made after.
//! - **How it ended** is the library's verdict, judged as the server judges a run of its
//!   own; the host judges it again, and finds the same. A run that ended cancelled ends with
//!   the job's cancel, which says who cancelled it.
//! - **What it leaves,** a dataset begun and not finished, an artifact in parts, a dataset
//!   opened, a hold on the lock, is dropped as its run ends, as a run in the server drops
//!   what it holds: each artifact in parts first, abandoned unless it finished.

use crate::abi::{Status, Str};
use crate::calls::{
    About, Begun, Holding, Lent, Opened, Parting, Reply, Request, Start, Swapped, Wrote,
};
use crate::host::{Bytes, Call, Calls, Dispatch, HOST};
use crate::json::Failure;
use crate::nodes::Shared;
use serde::Serialize;
use std::sync::Arc;
use tetera_ext_api::core::{Error, ErrorKind, Frame, Result};
use tetera_ext_api::data::{DatasetReader, DatasetWriter, PartsWriter};
use tetera_ext_api::job::{JobResult, LockGuard};
use tetera_ext_api::ui::{OwnerId, Settings, Stored, Values};
use tetera_ext_api::workflow::{Context, Device, Workflow, WorkflowDescriptor};

/// Why a run is refused a device's call, or a frame of the preview, without the
/// `instrument` permission.
pub(crate) const NOT_LENT: &str =
    "the instrument isn't lent: the manifest doesn't name the `instrument` permission";

/// The name that marks settings the library has migrated already, through the host's steps
/// after the first. No setting is named so, as a setting's name has no nul.
const MIGRATED: &str = "\0migrated";

/// A library's workflow, as the host's registry holds it.
pub(crate) struct ProxyWorkflow {
    /// Its library.
    shared: Arc<Shared>,
    /// Its descriptor, the library's, checked.
    descriptor: WorkflowDescriptor,
    /// Its settings, by its descriptor's schema, migrated by the library.
    settings: Settings,
    /// Whether its manifest names the `instrument` permission.
    instrument: bool,
}

impl ProxyWorkflow {
    /// The workflow `descriptor` describes, of `shared`'s library, lent the instrument if
    /// `instrument`.
    pub(crate) fn new(
        shared: Arc<Shared>,
        descriptor: WorkflowDescriptor,
        instrument: bool,
    ) -> Self {
        let to = descriptor.settings.version;
        let mut settings = Settings::new(descriptor.settings.clone());
        for from in 1..to {
            let (shared, id) = (shared.clone(), descriptor.id.clone());
            settings = settings.migration(from, move |values| step(&shared, &id, from, to, values));
        }
        Self {
            shared,
            descriptor,
            settings,
            instrument,
        }
    }
}

/// The host's step of the settings of `id`, a workflow or a device's owner, `device.<kind>`
/// (P2.25), from version `from`, of `to`: the first asks the library to migrate them all the
/// way, and marks them so, unless it is the last too; each after passes them on, and the
/// last takes the mark away.
#[allow(unsafe_code)]
pub(crate) fn step(
    shared: &Shared,
    id: &str,
    from: u32,
    to: u32,
    mut values: Values,
) -> Result<Values> {
    let last = from + 1 == to;
    let mark = |mut values: Values| {
        if !last {
            values.insert(MIGRATED.to_owned(), serde_json::Value::Bool(true));
        }
        values
    };
    if values.remove(MIGRATED).is_some() {
        return Ok(mark(values));
    }
    let stored = Stored::new(from, serde_json::Value::Object(values))?;
    let json = serde_json::to_string(&stored)
        .map_err(|e| Error::internal(format!("`{id}`'s settings won't serialise: {e}")))?;
    let mut call = Call::to(&shared.id);
    // SAFETY: the host's table is static; the call and both texts outlive the call to
    // `migrate`.
    let status = unsafe { (shared.table.migrate)(&HOST, call.ctx(), Str::of(id), Str::of(&json)) };
    ended(id, "migrate", status, &call)?;
    let answered = (call.answered.take())
        .ok_or_else(|| Error::internal(format!("`{id}`'s `migrate` answered nothing")))?;
    let values: Values = serde_json::from_str(&answered).map_err(|e| {
        Error::internal(format!(
            "`{id}`'s `migrate` answered what isn't settings: {e}"
        ))
    })?;
    Ok(mark(values))
}

/// What came of the call to the library's `function`, for `id`, a workflow or a device's
/// owner, that ended in `status`: an error, unless it answered OK and the host refused
/// nothing of it.
pub(crate) fn ended(id: &str, function: &str, status: Status, call: &Call) -> Result<()> {
    match status {
        Status::OK if call.failures.is_empty() => Ok(()),
        Status::OK | Status::FAILED | Status::PANICKED => Err(call.why().into_error()),
        Status(other) => Err(Error::internal(format!(
            "`{id}`: its `{function}` answered {other}, which ABI 1 has no status for"
        ))),
    }
}

impl Workflow for ProxyWorkflow {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    #[allow(unsafe_code)]
    fn check(&self, settings: &Values) -> Result<()> {
        let id = &self.descriptor.id;
        let json = serde_json::to_string(settings)
            .map_err(|e| Error::internal(format!("`{id}`'s settings won't serialise: {e}")))?;
        let mut call = Call::to(&self.shared.id);
        let check = self.shared.table.check;
        // SAFETY: the host's table is static; the call and both texts outlive the call to
        // `check`.
        let status = unsafe { check(&HOST, call.ctx(), Str::of(id), Str::of(&json)) };
        ended(id, "check", status, &call)
    }

    #[allow(unsafe_code)]
    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let (id, table) = (&self.descriptor.id, self.shared.table);
        let mut begun = Call::to(&self.shared.id);
        let mut run = 0;
        // SAFETY: the host's table is static; the call and the run's place outlive the call
        // to `start`.
        let status = unsafe { (table.start)(&HOST, begun.ctx(), &raw mut run) };
        ended(id, "start", status, &begun)?;
        // Its cancel crosses as the job's comes, on the thread that cancels it.
        let (cancel, library) = (table.cancel, self.shared.id.clone());
        let _cancel = ctx.cancel().on_cancel(move || {
            // SAFETY: the library's table lives as long as the process, and its `cancel` may
            // be called from any thread, at any time.
            let status = unsafe { cancel(run) };
            if status != Status::OK {
                let library = library.as_str();
                tracing::warn!(extension = library, "its `cancel` answered {}", status.0);
            }
        });
        let start = Start {
            workflow: id.clone(),
            settings,
            job: ctx.job(),
            claim: ctx.claim().clone(),
            project: ctx.project(),
            devices: lent(ctx),
            cancelled: ctx.cancel().is_cancelled(),
        };
        let start = serde_json::to_string(&start)
            .map_err(|e| Error::internal(format!("`{id}`'s start won't serialise: {e}")))?;
        let mut answers = Run {
            ctx,
            instrument: self.instrument,
            parts: Vec::new(),
            writers: Vec::new(),
            readers: Vec::new(),
            holds: Vec::new(),
        };
        let mut dispatch = Dispatch(&mut answers);
        let mut call = Call::to(&self.shared.id);
        call.calls = Some(std::ptr::from_mut(&mut dispatch).cast());
        // SAFETY: the host's table is static; the call, what answers the run's calls and the
        // start outlive the call to `work`; the run is the one `start` gave, run once.
        let status = unsafe { (table.work)(&HOST, call.ctx(), run, Str::of(&start)) };
        call.calls = None;
        // What the run left is dropped as it ends.
        drop(answers);
        match status {
            Status::OK if call.failures.is_empty() => {
                let answered = (call.answered.take())
                    .ok_or_else(|| Error::internal(format!("`{id}` ended without a result")))?;
                serde_json::from_str(&answered).map_err(|e| {
                    Error::internal(format!("`{id}` gave a result that isn't one: {e}"))
                })
            }
            // The library's run is told that it is cancelled, not who cancelled it: the job's
            // cancel says that.
            Status::CANCELLED if ctx.cancel().is_cancelled() => {
                Err(ctx.check().err().unwrap_or_else(|| call.why().into_error()))
            }
            // One that says it was cancelled, and wasn't: the run's outcome says so.
            Status::CANCELLED => Err(Failure {
                kind: ErrorKind::Cancelled,
                ..call.why()
            }
            .into_error()),
            Status::OK | Status::FAILED | Status::PANICKED => Err(call.why().into_error()),
            Status(other) => Err(Error::internal(format!(
                "`{id}`: its `work` answered {other}, which ABI 1 has no status for"
            ))),
        }
    }
}

/// The devices of the run `ctx` is, each by its role, with what it can do. A device of a
/// kind ABI 1 has no role for, which a later 1.x may add, isn't lent, and the log says so: a
/// library is given nothing its API lacks (ADR-0035, decision 3).
fn lent(ctx: &Context) -> Vec<Lent> {
    let devices = ctx.devices();
    let lent = (devices.roles().into_iter())
        .filter_map(|role| devices.get(role).map(|device| (role, device)));
    lent.filter_map(|(role, device)| match device {
        Device::Stage(stage) => Some(Lent::Stage {
            capabilities: stage.capabilities(),
        }),
        Device::Objective(turret) => Some(Lent::Objective {
            capabilities: turret.capabilities(),
        }),
        Device::Illumination(light) => Some(Lent::Illumination {
            capabilities: light.capabilities(),
        }),
        Device::Camera(camera) => Some(Lent::Camera {
            capabilities: camera.capabilities(),
        }),
        _ => {
            tracing::info!("the run's {role} isn't lent to its library: ABI 1 has no role for it");
            None
        }
    })
    .collect()
}

/// What answers a run's calls: the run's context, and what the run holds of the host's, by
/// the number it was given. What the run leaves is dropped as it ends, in the order of the
/// fields.
struct Run<'c, 'a> {
    /// The run's context.
    ctx: &'c Context<'a>,
    /// Whether it is lent the instrument.
    instrument: bool,
    /// The artifacts in parts it began: dropped before the datasets they are of, so each
    /// that didn't finish is abandoned while its dataset is still being written.
    parts: Vec<Option<Box<dyn PartsWriter + 'a>>>,
    /// The datasets it began.
    writers: Vec<Option<Box<dyn DatasetWriter + 'a>>>,
    /// The datasets it opened.
    readers: Vec<Option<Box<dyn DatasetReader>>>,
    /// Its holds on the lock.
    holds: Vec<Option<LockGuard>>,
}

impl Calls for Run<'_, '_> {
    fn call(&mut self, request: &str, given: Option<&[u8]>) -> (Status, Reply, Bytes) {
        let answered = serde_json::from_str::<Request>(request)
            .map_err(|e| Error::internal(format!("a call that isn't ABI 1's: {e}")))
            .and_then(|request| self.answer(request, given));
        // Found once it has answered: a wait the cancel ended finds it so.
        let cancelled = self.ctx.cancel().is_cancelled();
        match answered {
            Ok((answer, bytes)) => {
                let reply = Reply {
                    answer: Some(answer),
                    failure: None,
                    cancelled,
                };
                (Status::OK, reply, bytes)
            }
            Err(e) => {
                let reply = Reply::failed(Failure::of(&e), cancelled);
                (Status::FAILED, reply, Bytes::None)
            }
        }
    }
}

/// `value`, as JSON.
fn json(value: impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value)
        .map_err(|e| Error::internal(format!("an answer won't serialise: {e}")))
}

/// What a call that answers nothing answers, once `result` is done.
fn done(result: Result<()>) -> Result<serde_json::Value> {
    result.map(|()| serde_json::Value::Null)
}

/// `frame` as a reply gives it: its layout and metadata, and its samples lent.
fn framed(frame: Frame) -> Result<(serde_json::Value, Bytes)> {
    Ok((json(About::of(&frame))?, Bytes::Frame(frame)))
}

/// What the run holds as `n`, of what it calls `what`.
fn held<'h, T>(held: &'h mut [Option<T>], n: u64, what: &str) -> Result<&'h mut T> {
    let found = usize::try_from(n).ok().and_then(|n| held.get_mut(n));
    (found.and_then(Option::as_mut)).ok_or_else(|| {
        Error::internal(format!("a call that isn't ABI 1's: there is no {what} {n}"))
    })
}

/// What the run held as `n`, of what it calls `what`, taken from it.
fn taken<T>(held: &mut [Option<T>], n: u64, what: &str) -> Result<T> {
    let found = usize::try_from(n).ok().and_then(|n| held.get_mut(n));
    (found.and_then(Option::take)).ok_or_else(|| {
        Error::internal(format!("a call that isn't ABI 1's: there is no {what} {n}"))
    })
}

/// The number the next of `held` is given.
fn next<T>(held: &[T]) -> u64 {
    held.len() as u64
}

impl<'a> Run<'_, 'a> {
    /// The answer to `request`, given `given`, on the run's context: its JSON, and the bytes
    /// it lends.
    fn answer(
        &mut self,
        request: Request,
        given: Option<&[u8]>,
    ) -> Result<(serde_json::Value, Bytes)> {
        use Request::*;
        if request.uses_instrument() && !self.instrument {
            return Err(Error::invalid_argument(NOT_LENT));
        }
        let ctx = self.ctx;
        let cancel = ctx.cancel();
        let answer = match request {
            Progress { progress } => {
                ctx.progress(progress);
                done(Ok(()))
            }
            Log { level, message } => {
                ctx.log(level, message);
                done(Ok(()))
            }
            Now => json(ctx.now()),
            Utc => json(ctx.clock().utc()),
            WaitUntil { deadline } => json(ctx.clock().wait_until(deadline, cancel)?),
            Hold { timeout } => {
                let guard = ctx.hold(timeout)?;
                let hold = next(&self.holds);
                self.holds.push(Some(guard));
                json(Holding { hold })
            }
            LetGo { hold } => done(taken(&mut self.holds, hold, "hold").map(drop)),
            StageReading => json(ctx.stage()?.reading()?),
            StageMoveTo { target, speed } => done(ctx.stage()?.move_to(target, speed)),
            StageMoveBy { delta, speed } => done(ctx.stage()?.move_by(delta, speed)),
            StageJog { velocity } => done(ctx.stage()?.jog(velocity)),
            StageStopJog => done(ctx.stage()?.stop_jog()),
            StageHalt => done(ctx.stage()?.halt()),
            StageHome => done(ctx.stage()?.home()),
            StageWait { timeout } => json(ctx.stage()?.wait(timeout, cancel)?),
            StageBacklash => json(ctx.stage()?.backlash()),
            StageSetBacklash { backlash } => done(ctx.stage()?.set_backlash(backlash)),
            CameraCapabilities => json(ctx.camera()?.capabilities()),
            CameraConfig => json(ctx.camera()?.config()),
            CameraConfigure { config } => done(ctx.camera()?.configure(&config)),
            CameraStop => done(ctx.camera()?.stop()),
            CameraIsStreaming => json(ctx.camera()?.is_streaming()),
            CameraSnap { timeout } => return framed(ctx.camera()?.snap(timeout, cancel)?),
            CameraTrigger => done(ctx.camera()?.trigger()),
            CameraWait { timeout } => json(ctx.camera()?.wait(timeout, cancel)?),
            CameraFeatures => json(ctx.camera()?.features()),
            CameraFeature { name } => json(ctx.camera()?.feature(&name)?),
            CameraSetFeature { name, value } => done(ctx.camera()?.set_feature(&name, &value)),
            LightState { channel } => json(ctx.illumination()?.state(&channel)?),
            LightSet { channel, state } => done(ctx.illumination()?.set(&channel, state)),
            LightOn { channel } => done(ctx.illumination()?.on(&channel)),
            LightOff { channel } => done(ctx.illumination()?.off(&channel)),
            LightSetLevel { channel, level } => {
                done(ctx.illumination()?.set_level(&channel, level))
            }
            LightFlash {
                channel,
                level,
                duration,
            } => done(ctx.illumination()?.flash(&channel, level, duration)),
            LightWait { timeout } => json(ctx.illumination()?.wait(timeout, cancel)?),
            ObjectiveReading => json(ctx.objective()?.reading()?),
            ObjectiveSelect { name } => done(ctx.objective()?.select(&name)),
            ObjectiveWait { timeout } => json(ctx.objective()?.wait(timeout, cancel)?),
            Latest { since, timeout } => return framed(ctx.latest_frame(since, timeout)?),
            CreateProject { name } => json(ctx.store().create_project(&name)?),
            EnsureProject { name } => json(ctx.store().ensure_project(&name)?),
            Projects => json(ctx.store().projects()?),
            Begin { project, spec } => {
                // Into the run's project, the job's, as the run's context begins it.
                let writer: Box<dyn DatasetWriter + 'a> = if project == ctx.project() {
                    ctx.begin(spec)?
                } else {
                    ctx.store().begin(project, spec)?
                };
                let begun = Begun {
                    writer: next(&self.writers),
                    id: writer.id(),
                    written: writer.written(),
                };
                self.writers.push(Some(writer));
                json(begun)
            }
            List { query } => json(ctx.store().list(&query)?),
            Get { id } => json(ctx.store().get(id)?),
            Read { id } => {
                let reader = ctx.store().read(id)?;
                let opened = Opened {
                    reader: next(&self.readers),
                    dataset: reader.dataset().clone(),
                    spec: reader.spec().clone(),
                };
                self.readers.push(Some(reader));
                json(opened)
            }
            Delete { id } => done(ctx.store().delete(id)),
            Write {
                writer,
                layout,
                meta,
                record,
            } => {
                let samples = given
                    .ok_or_else(|| Error::internal("a call that isn't ABI 1's: no samples"))?;
                let frame = crate::calls::frame(About { layout, meta }, samples)?;
                let writer = held(&mut self.writers, writer, "dataset begun")?;
                let index = writer.write(&frame, record)?;
                let written = writer.written();
                json(Wrote { index, written })
            }
            Attach { writer, artifact } => {
                let writer = held(&mut self.writers, writer, "dataset begun")?;
                json(writer.attach(artifact, given.unwrap_or_default())?)
            }
            Finish { writer } => json(held(&mut self.writers, writer, "dataset begun")?.finish()?),
            Abandon { writer, reason } => {
                json(held(&mut self.writers, writer, "dataset begun")?.abandon(&reason)?)
            }
            DropWriter { writer } => {
                done(taken(&mut self.writers, writer, "dataset begun").map(drop))
            }
            AttachParts { writer, artifact } => {
                let writer = held(&mut self.writers, writer, "dataset begun")?;
                let parts = writer.attach_parts(artifact)?;
                let parting = Parting {
                    parts: next(&self.parts),
                };
                self.parts.push(Some(parts));
                json(parting)
            }
            WritePart { parts, name } => {
                let parts = held(&mut self.parts, parts, "artifact in parts")?;
                done(parts.part(&name, given.unwrap_or_default()))
            }
            FinishParts { parts } => {
                let parts = held(&mut self.parts, parts, "artifact in parts")?;
                json(parts.finish(given.unwrap_or_default())?)
            }
            AbandonParts { parts } => {
                done(held(&mut self.parts, parts, "artifact in parts")?.abandon())
            }
            DropParts { parts } => {
                done(taken(&mut self.parts, parts, "artifact in parts").map(drop))
            }
            Frames {
                reader,
                from,
                count,
            } => json(held(&mut self.readers, reader, "dataset opened")?.frames(from, count)?),
            Pixels { reader, index } => {
                let pixels = held(&mut self.readers, reader, "dataset opened")?.pixels(index)?;
                return Ok((serde_json::Value::Null, Bytes::Owned(pixels)));
            }
            Artifacts { reader } => {
                json(held(&mut self.readers, reader, "dataset opened")?.artifacts()?)
            }
            ArtifactBytes { reader, id } => {
                let reader = held(&mut self.readers, reader, "dataset opened")?;
                let bytes = reader.artifact_bytes(id)?;
                return Ok((serde_json::Value::Null, Bytes::Owned(bytes)));
            }
            PartsOf { reader } => json(held(&mut self.readers, reader, "dataset opened")?.parts()?),
            ArtifactParts {
                reader,
                id,
                from,
                count,
            } => {
                let reader = held(&mut self.readers, reader, "dataset opened")?;
                json(reader.artifact_parts(id, from, count)?)
            }
            ArtifactPart { reader, id, name } => {
                let reader = held(&mut self.readers, reader, "dataset opened")?;
                let bytes = reader.artifact_part(id, &name)?;
                return Ok((serde_json::Value::Null, Bytes::Owned(bytes)));
            }
            DropReader { reader } => {
                done(taken(&mut self.readers, reader, "dataset opened").map(drop))
            }
            LoadSettings { owner } => json(ctx.settings().load(&OwnerId::new(&owner)?)?),
            SwapSettings { owner, was, now } => {
                let owner = OwnerId::new(&owner)?;
                let mut changed = false;
                let kept = ctx.settings().update(&owner, &mut |kept| {
                    if kept == was {
                        Ok(now.clone())
                    } else {
                        changed = true;
                        Err(Error::busy("they changed"))
                    }
                });
                match kept {
                    Ok(kept) => json(Swapped {
                        swapped: true,
                        kept,
                    }),
                    Err(_) if changed => json(Swapped {
                        swapped: false,
                        kept: None,
                    }),
                    Err(e) => Err(e),
                }
            }
            SettingsOwners => json(ctx.settings().owners()?),
        };
        Ok((answer?, Bytes::None))
    }
}
