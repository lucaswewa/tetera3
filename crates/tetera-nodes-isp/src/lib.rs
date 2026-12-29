//! The ISP (plan §4.2, ADR-0039, ADR-0045): the current calibration set's corrections in the
//! live view, in the order a camera's ISP has them, their nodes, each with its CPU step and
//! its GPU twin, and the workflows that measure them.
//!
//! | Module | What | Whose |
//! |---|---|---|
//! | [`dark`] | Master darks, the workflow `dark`, and the nodes that subtract them | P3.06 |
//! | [`flat`] | A master flat, the workflow `flat`, and the nodes that divide it out | P3.06 |
//! | [`colour`] | White balance and a colour matrix, their workflows and nodes | P3.07 |
//! | [`denoise`] | A temporal mean and a bilateral filter, as the live view's nodes | P3.07 |
//!
//! The server makes an [`Isp`] over the calibration sets, `tetera-store`'s, and keeps it among
//! the host's services. It installs this crate as the extension [`EXTENSION`] with
//! [`register_with`], after the built-in extensions and before the packages, so that the
//! engine has its nodes (ADR-0015), and attaches the ISP to the devices it made with
//! [`Isp::attach`]. Its recipe maker, and the `preview` Thing's with a node in the live view
//! (ADR-0034), build on [`Isp::preview`].
//!
//! **What a step corrects** (ADR-0045). A frame reaches a step without its metadata, so the
//! steps go by the camera as it is set: [`Isp::now`], its setup, exposure and gain, kept from
//! its events and its turret's. As each frame comes, a step looks up the current version of
//! that setup's set, and corrects the frame with the part of it that fits: the dark of the
//! camera's exposure and gain, the flat once its own dark is taken, the white balance and
//! the colour matrix (ADR-0046). A frame nothing fits, or whose raster isn't the master's,
//! as a zoomed preview's isn't, passes through as it came, and so does every frame until the
//! ISP is attached. A step that can't read or apply a part says so once and passes its
//! frames through: no correction fails a frame.
//!
//! **The ISP's order in the preview** is a camera's: the dark, the flat and the white
//! balance on the mosaic, then demosaicing, the colour matrix, and P1.14's resize and display.
//! Denoising is the live view's node to choose (ADR-0034), after the resize: its temporal
//! mean follows the stage too, [`Isp::stage`], so that it never blends two views.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_acquire::Shape;
//! use tetera_ext_api::core::ManualClock;
//! use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
//! use tetera_ext_api::ui::MemorySettings;
//! use tetera_nodes_isp::Isp;
//! use tetera_nodes_stock::preview;
//!
//! let folder = std::env::temp_dir().join("tetera-isp-doc");
//! let settings = Arc::new(MemorySettings::new());
//! let sets = tetera_store::calibration::open(&folder, settings, Arc::new(ManualClock::default()))?;
//! let isp = Isp::new(sets);
//! let format = PixelFormat::Bayer16 { pattern: BayerPattern::Rggb, significant_bits: 12 };
//! let shape = Shape { format, region: (1920, 1440), bin: 2, size: (960, 720), quality: 80 };
//! let stock = preview::recipe(shape.format, shape.size, shape.bin, shape.quality)?;
//! // The dark, the flat and the white balance go in before the mosaic is binned, and the
//! // colour matrix after it is demosaiced.
//! let recipe = isp.preview(stock, &shape)?;
//! let ids: Vec<&str> = recipe.nodes.iter().map(|n| n.id.as_str()).collect();
//! let order = ["dark", "flat", "white_balance", "bin", "rgb", "colour_matrix", "fit"];
//! assert_eq!(ids, [&order[..], &["display", "jpeg"]].concat());
//! assert_eq!(recipe.nodes[3].inputs["raw"], "white_balance.raw");
//! assert_eq!(recipe.nodes[6].inputs["image"], "colour_matrix.image");
//! // Until the ISP is attached to a camera, its steps pass every frame through.
//! assert!(isp.now().is_none());
//! # Ok::<(), tetera_ext_api::core::Error>(())
//! ```

// Declared here by M3's kickoff, so that each phase owns only its own folder (plan §7.3).
pub mod colour;
pub mod dark;
pub mod denoise;
pub mod flat;

use std::fmt;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_acquire::Shape;
use tetera_calibration::Setup;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Result;
use tetera_ext_api::core::geometry::StagePos;
use tetera_ext_api::hal::camera::{Camera, CameraCapabilities, CameraConfig, CameraEvent};
use tetera_ext_api::hal::objective::{ObjectiveTurret, TurretEvent};
use tetera_ext_api::hal::stage::{Stage, StageEvent, StageState};
use tetera_ext_api::node::Recipe;
use tetera_ext_api::workflow::Devices;
use tetera_store::calibration::Calibrations;

/// The extension's ID, as the server installs it.
pub const EXTENSION: &str = "tetera.nodes-isp";

/// The extension's name, for people.
pub const NAME: &str = "The ISP";

/// The ISP: the calibration sets its steps read, the camera whose frames they correct, and
/// how they go into the preview's recipe.
pub struct Isp {
    calibrations: Arc<Calibrations>,
    viewing: Mutex<Option<Viewing>>,
}

impl fmt::Debug for Isp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Isp")
            .field("calibrations", &self.calibrations)
            .field("attached", &self.is_attached())
            .finish()
    }
}

impl Isp {
    /// The ISP over `calibrations`, the instrument's calibration sets, attached to no camera
    /// yet.
    pub fn new(calibrations: Arc<Calibrations>) -> Isp {
        Isp {
            calibrations,
            viewing: Mutex::new(None),
        }
    }

    /// The calibration sets its steps read.
    pub fn calibrations(&self) -> &Arc<Calibrations> {
        &self.calibrations
    }

    /// Attaches the ISP to `devices`, the instrument's: its steps correct the frames of their
    /// camera, as it is set from now on, through the objective their turret has in place, in
    /// place of any it was attached to. Without a camera it is attached to none, and its
    /// steps pass every frame through.
    ///
    /// It reads the camera's settings once here, and then follows the camera's events, the
    /// turret's and the stage's: a step asks nothing of any as a frame comes.
    pub fn attach(&self, devices: &Devices) {
        let viewing = devices.camera().ok().map(|camera| {
            let turret = devices.objective().ok().cloned();
            let stage = devices.stage().ok().cloned();
            Viewing::new(camera.clone(), turret, stage)
        });
        *self.viewing() = viewing;
    }

    /// Whether it is attached to a camera.
    pub fn is_attached(&self) -> bool {
        self.viewing().is_some()
    }

    /// The camera as it is set now, as its events last said: none until the ISP is attached,
    /// and while the camera's capabilities refuse its own settings.
    pub fn now(&self) -> Option<Arc<Now>> {
        let mut viewing = self.viewing();
        let viewing = viewing.as_mut()?;
        viewing.follow();
        viewing.now.clone()
    }

    /// The stage as its events last said: still, and never seen to change, until the ISP is
    /// attached to an instrument with a stage.
    pub fn stage(&self) -> StageSeen {
        let mut viewing = self.viewing();
        match viewing.as_mut() {
            Some(viewing) => {
                viewing.follow();
                viewing.stage.seen
            }
            None => StageSeen::STILL,
        }
    }

    /// `recipe`, P1.14's preview recipe for a session's `shape`, with the ISP's steps put in,
    /// each module's in turn: dark, flat, then colour. Each step reads the current set as it
    /// runs, and gives a frame back as it came where nothing in the set fits it, so that the
    /// recipe plans and runs wherever P1.14's does: a failure with a node in the live view is
    /// the node's (ADR-0034).
    pub fn preview(&self, recipe: Recipe, shape: &Shape) -> Result<Recipe> {
        let recipe = dark::preview(self, recipe, shape)?;
        let recipe = flat::preview(self, recipe, shape)?;
        colour::preview(self, recipe, shape)
    }

    /// The camera it is attached to, locked.
    fn viewing(&self) -> MutexGuard<'_, Option<Viewing>> {
        self.viewing.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What registers the ISP's nodes and workflows, reading `isp`'s calibration sets, as the
/// extension [`EXTENSION`]: for [`extension::from_fn`](tetera_ext_api::extension::from_fn),
/// before the engine takes the registrar's nodes.
pub fn register_with(isp: Arc<Isp>) -> impl Fn(&mut Registrar) -> Result<()> + Send + Sync {
    move |r: &mut Registrar| {
        dark::register(r, &isp)?;
        flat::register(r, &isp)?;
        colour::register(r, &isp)?;
        denoise::register(r, &isp)
    }
}

/// The camera as it is set: what a correction is chosen by.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    /// Its setup, which names its calibration set.
    pub setup: Setup,
    /// Its exposure, ms.
    pub exposure_ms: f64,
    /// Its gain, as a factor: 1 where it sets none.
    pub gain: f64,
}

impl Now {
    /// A camera of `capabilities` set as `config`, through the objective named `objective`:
    /// its setup as `tetera-calibration`'s [`Setup::of`] makes it. The camera's capabilities
    /// refusing the configuration are the error.
    pub fn of(
        capabilities: &CameraCapabilities,
        config: &CameraConfig,
        objective: Option<&str>,
    ) -> Result<Now> {
        let layout = capabilities.layout(config)?;
        let setup = Setup {
            camera: capabilities.model.clone(),
            serial: capabilities.serial.clone(),
            mode: config.mode,
            format: config.format,
            binning: config.binning,
            roi: config.roi,
            width: layout.width,
            height: layout.height,
            objective: objective.map(str::to_owned),
        };
        Ok(Now {
            setup,
            exposure_ms: config.exposure.as_secs_f64() * 1e3,
            gain: config.frame_gain(),
        })
    }
}

/// The stage as the ISP's steps see it, from its events: what a step that keeps frames, as
/// the temporal mean does, starts again by, as the view it keeps moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageSeen {
    /// The times it was seen to start or end a move, to come back, or at a new place, since
    /// the ISP was attached.
    pub changes: u64,
    /// Whether it is still: idle, in alarm, or no stage at all.
    pub still: bool,
}

impl StageSeen {
    /// A stage never seen to move: as there is none.
    pub const STILL: StageSeen = StageSeen {
        changes: 0,
        still: true,
    };
}

/// The name of the objective `turret` has in place: none while it turns, before the user
/// has said, or with no turret. The setup's objective, for the steps and the workflows alike.
pub fn in_place(turret: Option<&dyn ObjectiveTurret>) -> Option<String> {
    let reading = turret?.reading().ok()?;
    reading.objective.map(|objective| objective.name)
}

/// The camera the ISP is attached to, as its events, its turret's and its stage's last said.
struct Viewing {
    camera: Arc<dyn Camera>,
    turret: Option<Arc<dyn ObjectiveTurret>>,
    camera_events: Receiver<CameraEvent>,
    turret_events: Option<Receiver<TurretEvent>>,
    capabilities: CameraCapabilities,
    config: CameraConfig,
    objective: Option<String>,
    now: Option<Arc<Now>>,
    stage: Following,
}

/// The stage, as its events last said.
struct Following {
    events: Option<Receiver<StageEvent>>,
    position: Option<StagePos>,
    seen: StageSeen,
}

impl Following {
    /// `stage`, read once, and followed from here; none, still.
    fn new(stage: Option<Arc<dyn Stage>>) -> Following {
        let Some(stage) = stage else {
            return Following {
                events: None,
                position: None,
                seen: StageSeen::STILL,
            };
        };
        // Subscribed first, as the camera is.
        let events = stage.subscribe();
        let reading = stage.reading().ok();
        Following {
            events: Some(events),
            position: reading.as_ref().map(|r| r.position),
            seen: StageSeen {
                changes: 0,
                still: reading.is_none_or(|r| still(r.state)),
            },
        }
    }

    /// The events since the last look taken in.
    fn follow(&mut self) {
        let Some(events) = &self.events else {
            return;
        };
        for event in events.try_iter() {
            match event {
                StageEvent::State { state, position } => {
                    let still = still(state);
                    if still != self.seen.still || self.position != Some(position) {
                        self.seen.changes += 1;
                    }
                    self.seen.still = still;
                    self.position = Some(position);
                }
                StageEvent::Disconnected { .. } | StageEvent::Reconnected { .. } => {
                    self.seen.changes += 1;
                    self.position = None;
                }
                _ => {}
            }
        }
    }
}

/// Whether a stage in `state` is still.
fn still(state: StageState) -> bool {
    matches!(state, StageState::Idle | StageState::Alarm)
}

impl Viewing {
    /// `camera`, read once, and followed from here, through `turret`'s objective, and with
    /// `stage`'s moves.
    fn new(
        camera: Arc<dyn Camera>,
        turret: Option<Arc<dyn ObjectiveTurret>>,
        stage: Option<Arc<dyn Stage>>,
    ) -> Viewing {
        // Subscribed first, so that no change between the reading and the events is lost.
        let camera_events = camera.subscribe();
        let turret_events = turret.as_ref().map(|t| t.subscribe());
        let mut viewing = Viewing {
            capabilities: camera.capabilities(),
            config: camera.config(),
            objective: in_place(turret.as_deref()),
            camera,
            turret,
            camera_events,
            turret_events,
            now: None,
            stage: Following::new(stage),
        };
        viewing.made();
        viewing
    }

    /// The events since the last look taken in: a new configuration as the camera says it;
    /// the camera read again where a feature it sets, or its coming back, may have changed
    /// it; and the objective as the turret turns.
    fn follow(&mut self) {
        let (mut changed, mut reread) = (false, false);
        for event in self.camera_events.try_iter() {
            match event {
                // Said too when the camera's capabilities changed.
                CameraEvent::Configured { config } => {
                    self.config = config;
                    self.capabilities = self.camera.capabilities();
                    changed = true;
                }
                CameraEvent::Settled { config } => {
                    self.config = config;
                    changed = true;
                }
                CameraEvent::FeatureSet { .. } | CameraEvent::Reconnected { .. } => reread = true,
                _ => {}
            }
        }
        if reread {
            self.capabilities = self.camera.capabilities();
            self.config = self.camera.config();
            changed = true;
        }
        if let Some(events) = &self.turret_events {
            for event in events.try_iter() {
                match event {
                    TurretEvent::Turning { .. } => self.objective = None,
                    TurretEvent::InPlace { objective } => self.objective = Some(objective.name),
                    _ => {
                        self.objective = in_place(self.turret.as_deref());
                    }
                }
                changed = true;
            }
        }
        if changed {
            self.made();
        }
        self.stage.follow();
    }

    /// [`Now`] made again from what it holds.
    fn made(&mut self) {
        let made = Now::of(&self.capabilities, &self.config, self.objective.as_deref());
        self.now = match made {
            Ok(now) => Some(Arc::new(now)),
            Err(e) => {
                tracing::warn!(error = %e, "the ISP corrects nothing while the camera's settings make no frame");
                None
            }
        };
    }
}

/// What the ISP's steps share: how a correction picks its part of the current set, prepares
/// it once, and applies it on the CPU or on the GPU, or passes a frame through; and where its
/// step goes into the preview's recipe.
pub(crate) mod step {
    use super::{Isp, Now};
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use tetera_compute::CudaBackend;
    use tetera_ext_api::core::frame::PixelFormat;
    use tetera_ext_api::core::{Error, Result};
    use tetera_ext_api::node::{
        Channels, Context, DeviceValue, Image, NodeUse, Raster, Recipe, Sample, Step, Value,
    };
    use tetera_imaging::{ImageMut, ImageRef, Integer};
    use tetera_store::calibration::{Calibrations, Master, Version};

    /// A correction: the part of a set it applies, how it prepares it on the host, and how it
    /// applies what it prepared to a frame, on the host and on a CUDA device, bit for bit
    /// alike.
    pub(crate) trait Correction: Send + 'static {
        /// What it picks from a version: the masters of its part, for the dark and the flat;
        /// its numbers and the version that measured them, for the colour's parts (P3.07). A
        /// step prepares again whenever what it picks changes.
        type Picked: Clone + PartialEq + Send + 'static;

        /// What it applies to frames of the camera as `now` has it, from `version`, the
        /// current version of the camera's set: none if none fits.
        fn pick(&self, version: &Version, now: &Now) -> Option<Self::Picked>;

        /// Whether what it picked applies to frames of `raster`: else they pass through.
        fn fits(&self, picked: &Self::Picked, raster: Raster) -> bool;

        /// What it applies, made on the host from what it `picked`, of the set `set`.
        fn prepare(&self, sets: &Calibrations, set: u32, picked: &Self::Picked) -> Result<Value>;

        /// `frame` corrected by `prepared`, on the host.
        fn cpu(&self, frame: &Value, prepared: &Value) -> Result<Value>;

        /// `frame` corrected by `prepared`, both on `gpu`.
        fn cuda(
            &self,
            gpu: &CudaBackend,
            frame: &DeviceValue,
            prepared: &DeviceValue,
        ) -> Result<Value>;
    }

    /// Whether every one of `masters` is of `raster`: the dark's and the flat's fit.
    pub(crate) fn of_raster(masters: &[Master], raster: Raster) -> bool {
        masters.iter().all(|m| m.raster == raster)
    }

    /// What a step applies: the set's part, picked from its current version.
    #[derive(Debug, Clone, PartialEq)]
    struct Pick<P> {
        set: u32,
        picked: P,
    }

    /// What a step prepared, for what it picked: on the host, and its copy on the GPU it last
    /// ran on.
    struct Held<P> {
        pick: Pick<P>,
        host: Value,
        device: Option<(String, DeviceValue)>,
    }

    /// The step of the correction `C`: each frame corrected as the current set has it, or
    /// passed through. It gives its frame as it came besides, where it is an image node's.
    pub(crate) struct Correcting<C: Correction> {
        node: &'static str,
        isp: Arc<Isp>,
        correction: C,
        uncorrected: bool,
        held: Option<Held<C::Picked>>,
        failed: Option<Pick<C::Picked>>,
    }

    impl<C: Correction> Correcting<C> {
        /// The step of the node `node`, correcting by `correction` from `isp`'s sets; giving
        /// its frame as it came besides if `uncorrected`.
        pub(crate) fn new(
            node: &'static str,
            isp: Arc<Isp>,
            correction: C,
            uncorrected: bool,
        ) -> Self {
            Self {
                node,
                isp,
                correction,
                uncorrected,
                held: None,
                failed: None,
            }
        }

        /// `frame` corrected, if a master fits it and applies: none where it passes through.
        /// A pick that fails is said once, and passed through until the set changes.
        fn corrected(&mut self, context: &Context<'_>, frame: &Value) -> Option<Value> {
            let pick = self.pick(frame)?;
            if self.failed.as_ref() == Some(&pick) {
                return None;
            }
            match self.apply(context, frame, &pick) {
                Ok(corrected) => Some(corrected),
                Err(e) => {
                    tracing::warn!(
                        node = self.node,
                        set = pick.set,
                        error = %e,
                        "a correction passes its frames through until its set changes"
                    );
                    self.held = None;
                    self.failed = Some(pick);
                    None
                }
            }
        }

        /// What fits `frame` now: the current set's part for the camera as it is set, if it
        /// applies to the frame's raster.
        fn pick(&self, frame: &Value) -> Option<Pick<C::Picked>> {
            let now = self.isp.now()?;
            let current = self.isp.calibrations().current(&now.setup)?;
            let picked = self.correction.pick(&current.version, &now)?;
            let raster = frame.raster()?;
            let fits = self.correction.fits(&picked, raster);
            fits.then_some(Pick {
                set: current.set,
                picked,
            })
        }

        /// `frame` corrected by what `pick` picked, prepared once, where the context runs it.
        fn apply(
            &mut self,
            context: &Context<'_>,
            frame: &Value,
            pick: &Pick<C::Picked>,
        ) -> Result<Value> {
            if self.held.as_ref().is_none_or(|held| held.pick != *pick) {
                let sets = self.isp.calibrations();
                let host = self.correction.prepare(sets, pick.set, &pick.picked)?;
                self.held = Some(Held {
                    pick: pick.clone(),
                    host,
                    device: None,
                });
            }
            let held = self.held.as_mut().expect("prepared just now");
            let (Some(gpu), Value::Device(on_gpu)) = (context.gpu(), frame) else {
                return self.correction.cpu(frame, &held.host);
            };
            let Some(cuda) = CudaBackend::from_gpu(gpu) else {
                // Another GPU: through the host, and back.
                let host = gpu.download(on_gpu)?;
                let corrected = self.correction.cpu(&host, &held.host)?;
                return gpu.upload(&corrected).map(Value::Device);
            };
            let prepared = match &held.device {
                Some((name, prepared)) if name == gpu.name() => prepared.clone(),
                _ => {
                    let prepared = gpu.upload(&held.host)?;
                    held.device = Some((gpu.name().to_owned(), prepared.clone()));
                    prepared
                }
            };
            self.correction.cuda(cuda, on_gpu, &prepared)
        }
    }

    impl<C: Correction> Step for Correcting<C> {
        fn run(&mut self, context: &Context<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
            let [frame] = inputs else {
                return Err(given(self.node, inputs));
            };
            let out = self.corrected(context, frame);
            let out = out.unwrap_or_else(|| (*frame).clone());
            Ok(match self.uncorrected {
                true => vec![out, (*frame).clone()],
                false => vec![out],
            })
        }
    }

    /// What a step given something its node doesn't take says: the checks before a step runs
    /// promise it never is, so it is a bug.
    pub(crate) fn given(node: &str, inputs: &[&Value]) -> Error {
        let what: Vec<String> = inputs.iter().map(|v| v.port_type().to_string()).collect();
        let on = match inputs.iter().any(|v| v.on_gpu()) {
            true => ", on a GPU",
            false => "",
        };
        Error::internal(format!("{node} was given {}{on}", what.join(" and ")))
    }

    /// `image`, as `tetera-imaging` reads it.
    pub(crate) fn view<T: Sample + Integer>(image: &Image<T>) -> Result<ImageRef<'_, T>> {
        let channels = image.channels().count() as u8;
        ImageRef::new(
            image.width(),
            image.height(),
            channels,
            image.stride(),
            image.samples(),
        )
    }

    /// An image of `width × height` pixels of `channels`, its rows packed, as `fill` writes
    /// it.
    pub(crate) fn written<T: Sample + Integer>(
        width: u32,
        height: u32,
        channels: Channels,
        fill: impl FnOnce(ImageMut<'_, T>) -> Result<()>,
    ) -> Result<Image<T>> {
        let n = width as usize * height as usize * channels.count();
        let mut samples = vec![T::default(); n];
        let count = channels.count() as u8;
        fill(ImageMut::packed(width, height, count, &mut samples)?)?;
        Image::new(width, height, channels, samples)
    }

    /// The bytes a packed row of `raster` takes.
    pub(crate) fn pitch(raster: Raster) -> usize {
        raster.width as usize * raster.channels().count() * raster.sample().bytes()
    }

    /// Where the ISP's steps go into the preview's recipe for frames of a format: before the
    /// node that takes the frame first, at its input.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct Seam {
        /// That node's id in the recipe.
        pub(crate) before: &'static str,
        /// Its input, which the step's own input and output are named as.
        pub(crate) input: &'static str,
        /// Whether the frames are raw mosaics, as against images.
        pub(crate) mosaic: bool,
    }

    /// The seam for frames of `format`: before `bin` for a Bayer mosaic, before `fit` for grey
    /// and RGB; none for what the preview doesn't show.
    pub(crate) fn seam(format: PixelFormat) -> Option<Seam> {
        match format {
            PixelFormat::Bayer8 { .. } | PixelFormat::Bayer16 { .. } => Some(Seam {
                before: "bin",
                input: "raw",
                mosaic: true,
            }),
            PixelFormat::Mono8
            | PixelFormat::Mono16 { .. }
            | PixelFormat::Rgb8
            | PixelFormat::Rgb16 => Some(Seam {
                before: "fit",
                input: "image",
                mosaic: false,
            }),
            _ => None,
        }
    }

    /// `recipe` with the step `id`, of `node` with `parameters`, put in at `seam`: what fed
    /// the seam's input feeds the step, and the step's output of the same name feeds the
    /// seam's input. As it came if the recipe has no such node, or has a step `id` already.
    pub(crate) fn put_in(
        mut recipe: Recipe,
        seam: Seam,
        id: &str,
        node: &str,
        parameters: serde_json::Map<String, serde_json::Value>,
    ) -> Recipe {
        if recipe.nodes.iter().any(|n| n.id == id) {
            return recipe;
        }
        let Some(at) = recipe.nodes.iter().position(|n| n.id == seam.before) else {
            return recipe;
        };
        let Some(from) = recipe.nodes[at].inputs.get(seam.input).cloned() else {
            return recipe;
        };
        let output = format!("{id}.{}", seam.input);
        recipe.nodes[at]
            .inputs
            .insert(seam.input.to_owned(), output);
        let step = NodeUse {
            id: id.to_owned(),
            node: node.to_owned(),
            version: None,
            parameters,
            inputs: BTreeMap::from([(seam.input.to_owned(), from)]),
        };
        recipe.nodes.insert(at, step);
        recipe
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
    use tetera_ext_api::core::{Clock, ManualClock};
    use tetera_ext_api::extension::{self, About};
    use tetera_ext_api::node::NodeUse;
    use tetera_ext_api::ui::MemorySettings;
    use tetera_ext_api::version;
    use tetera_ext_api::workflow::Device;
    use tetera_ext_api::workflow::fake::FakeInstrument;
    use tetera_nodes_stock::preview;

    fn isp(name: &str) -> Arc<Isp> {
        let folder = std::env::temp_dir().join(format!("tetera-isp-unit-{name}"));
        let settings = Arc::new(MemorySettings::new());
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let sets = tetera_store::calibration::open(&folder, settings, clock).unwrap();
        Arc::new(Isp::new(sets))
    }

    #[test]
    fn it_installs_as_an_extension_registering_its_nodes_and_workflows() {
        let mut registrar = Registrar::new();
        let about = About::new(EXTENSION, NAME, version::version());
        registrar
            .install(&extension::from_fn(about, register_with(isp("install"))))
            .unwrap();
        assert_eq!(registrar.extensions().len(), 1);
        for node in [
            "tetera.isp.dark",
            "tetera.isp.dark_image",
            "tetera.isp.flat",
            "tetera.isp.flat_image",
            "tetera.isp.white_balance",
            "tetera.isp.white_balance_image",
            "tetera.isp.colour_matrix",
            "tetera.isp.temporal_mean",
            "tetera.isp.bilateral",
        ] {
            let found = registrar.nodes().find(node, None).unwrap();
            let descriptor = found.descriptor();
            descriptor.check().unwrap();
            assert!(descriptor.live && descriptor.stateful, "{node}");
        }
        let workflows = [
            dark::ID,
            flat::ID,
            colour::WHITE_BALANCE,
            colour::COLOUR_MATRIX,
        ];
        for workflow in workflows {
            assert!(registrar.workflows().get(workflow).is_some(), "{workflow}");
        }
    }

    #[test]
    fn the_steps_go_in_before_the_frame_is_binned_or_resized_for_every_format_shown() {
        let isp = isp("seam");
        let formats = [
            PixelFormat::Bayer16 {
                pattern: BayerPattern::Grbg,
                significant_bits: 12,
            },
            PixelFormat::Bayer8 {
                pattern: BayerPattern::Rggb,
            },
            PixelFormat::Mono8,
            PixelFormat::Mono16 {
                significant_bits: 12,
            },
            PixelFormat::Rgb8,
            PixelFormat::Rgb16,
        ];
        for format in formats {
            let shape = Shape {
                format,
                region: (640, 480),
                bin: 1,
                size: (320, 240),
                quality: 60,
            };
            let stock = preview::recipe(format, shape.size, shape.bin, shape.quality).unwrap();
            let recipe = isp.preview(stock.clone(), &shape).unwrap();
            let seam = step::seam(format).unwrap();
            let ids: Vec<&str> = recipe.nodes.iter().map(|n| n.id.as_str()).collect();
            let at = ids.iter().position(|id| *id == seam.before).unwrap();
            // At the seam: the dark and the flat, then the colour's steps that go there.
            let (colour, bits): (&[&str], Option<u8>) = match format {
                PixelFormat::Bayer16 { .. } | PixelFormat::Bayer8 { .. } => {
                    (&["white_balance"], None)
                }
                PixelFormat::Rgb8 => (&["white_balance", "colour_matrix"], Some(8)),
                PixelFormat::Rgb16 => (&["white_balance", "colour_matrix"], Some(16)),
                _ => (&[], None),
            };
            let ours = [&["dark", "flat"][..], colour].concat();
            assert_eq!(&ids[at - ours.len()..at], ours, "{format:?}");
            // Each fed by the one before it, the first by the recipe's input, and the seam's
            // node by the last.
            let mut from = preview::INPUT.to_owned();
            for (k, id) in ours.iter().enumerate() {
                let step = &recipe.nodes[at - ours.len() + k];
                assert_eq!(step.inputs[seam.input], from, "{format:?}: {id}");
                from = format!("{id}.{}", seam.input);
            }
            assert_eq!(recipe.nodes[at].inputs[seam.input], from, "{format:?}");
            let node = |id: &str| recipe.nodes.iter().find(|n| n.id == id);
            let (dark_node, flat_node, balance_node) = match seam.mosaic {
                true => (
                    "tetera.isp.dark",
                    "tetera.isp.flat",
                    "tetera.isp.white_balance",
                ),
                false => (
                    "tetera.isp.dark_image",
                    "tetera.isp.flat_image",
                    "tetera.isp.white_balance_image",
                ),
            };
            assert_eq!(node("dark").unwrap().node, dark_node);
            assert_eq!(node("flat").unwrap().node, flat_node);
            if let Some(balance) = node("white_balance") {
                assert_eq!(balance.node, balance_node);
                let told = balance.parameters.get("significant_bits");
                assert_eq!(told.and_then(|b| b.as_u64()), bits.map(u64::from));
            }
            // A mosaic's colour matrix goes after demosaicing, before the resize, told the
            // mosaic's bits; an image's, at the seam.
            let matrix = node("colour_matrix");
            match format {
                PixelFormat::Bayer16 { .. } | PixelFormat::Bayer8 { .. } => {
                    let matrix = matrix.expect("a mosaic's colour matrix");
                    assert_eq!(matrix.inputs["image"], "rgb.image");
                    assert_eq!(node("fit").unwrap().inputs["image"], "colour_matrix.image");
                    let told = matrix.parameters["significant_bits"].as_u64();
                    let want = match format {
                        PixelFormat::Bayer16 { .. } => 12,
                        _ => 8,
                    };
                    assert_eq!(told, Some(want), "{format:?}");
                }
                PixelFormat::Mono8 | PixelFormat::Mono16 { .. } => {
                    assert!(matrix.is_none(), "grey has no colour");
                }
                _ => {
                    let told = matrix.unwrap().parameters["significant_bits"].as_u64();
                    assert_eq!(told, bits.map(u64::from));
                }
            }
            // The rest is as it was.
            let ours = ["dark", "flat", "white_balance", "colour_matrix"];
            let others: Vec<&NodeUse> = (recipe.nodes.iter())
                .filter(|n| !ours.contains(&n.id.as_str()) && n.id != seam.before && n.id != "fit")
                .collect();
            let stocks: Vec<&NodeUse> = (stock.nodes.iter())
                .filter(|n| n.id != seam.before && n.id != "fit")
                .collect();
            assert_eq!(others, stocks, "{format:?}");
            // Put in once, however often the ISP is asked.
            assert_eq!(isp.preview(recipe.clone(), &shape).unwrap(), recipe);
        }
        // A grey camera's words carry their bits to the flat, whose gains clamp there.
        let shape = Shape {
            format: PixelFormat::Mono16 {
                significant_bits: 10,
            },
            region: (64, 48),
            bin: 1,
            size: (64, 48),
            quality: 60,
        };
        let stock = preview::recipe(shape.format, shape.size, 1, 60).unwrap();
        let recipe = isp.preview(stock, &shape).unwrap();
        let flat = recipe.nodes.iter().find(|n| n.id == "flat").unwrap();
        assert_eq!(flat.parameters["significant_bits"], 10);
    }

    #[test]
    fn until_it_is_attached_it_corrects_nothing_and_then_it_follows_the_camera() {
        let isp = isp("follow");
        assert!(!isp.is_attached());
        assert_eq!(isp.now(), None);
        let bench = FakeInstrument::new();
        let camera: Arc<dyn Camera> = bench.camera.clone();
        let devices = Devices::new()
            .with(Device::Camera(camera.clone()))
            .with(Device::Objective(bench.objective.clone()));
        isp.attach(&devices);
        assert!(isp.is_attached());
        let objective = in_place(Some(&*bench.objective));
        assert!(objective.is_some(), "the fake turret has one in place");
        let now = isp.now().expect("attached");
        let made = Setup::of(&*camera, objective.as_deref()).unwrap();
        assert_eq!(now.setup, made, "the setup as tetera-calibration makes it");
        // A new exposure and gain reach it by the camera's events.
        let mut config = camera.config();
        config.exposure = Duration::from_millis(37);
        config.gain = Some(2.5);
        camera.configure(&config).unwrap();
        let now = isp.now().unwrap();
        assert_eq!((now.exposure_ms, now.gain), (37.0, 2.5));
        assert_eq!(
            now.setup,
            Setup::of(&*camera, objective.as_deref()).unwrap()
        );
        // Attached to devices with no camera, it corrects nothing again.
        isp.attach(&Devices::new());
        assert!(!isp.is_attached());
        assert_eq!(isp.now(), None);
    }
}
