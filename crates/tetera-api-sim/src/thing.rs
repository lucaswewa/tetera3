//! The `simulation` Thing, over the host's simulated stage and camera.

use crate::faults::{CameraFaults, Faults, Inject, StageFaults, Told};
use crate::panel;
use crate::slide::{
    COLOURS_PATTERN, PictureInfo, REPEAT_PERIOD_UM, SampleType, Slide, format_colours,
    parse_colours,
};
use crate::truth::{CameraTruthInfo, StageTruthInfo, Truths};
use crate::upload;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use teta_wot::PropValue;
use teta_wot::prelude::{
    Action, ActionCtx, Constraints, FunctionalProperty, NoInput, PropertyError, Server, Thing,
    ThingCtx, ThingDefinition,
};
use tetera_api_core::panels::{self, ServedPanel};
use tetera_api_core::{Host, error, names, units};
use tetera_core::{Error, Result};
use tetera_ext_api::hal::{Camera, Stage};
use tetera_ext_api::ui::{Affordance, AffordanceKind, Panel};
use tetera_sim_camera::camera::MOST_NOISE;
use tetera_sim_camera::{CameraFault, VirtualCamera};
use tetera_sim_sample::blobs::MOST_DENSITY;
use tetera_sim_sample::slide::MOST_PICTURE_PIXEL;
use tetera_sim_sample::{LEAST_PIXEL, Layout, Picture, Stain};
use tetera_sim_stage::{StageFault, VirtualStage};

/// What lies on the slide.
pub(crate) const SAMPLE_TYPE: &str = "sample_type";
/// Whether the slide is on the stage.
pub(crate) const SAMPLE_LOADED: &str = "sample_loaded";
/// The blobs' density.
pub(crate) const BLOB_DENSITY: &str = "blob_density";
/// The blobs' colours.
pub(crate) const COLOUR: &str = "colour";
/// Whether the blobs repeat.
pub(crate) const REPEATING: &str = "repeating";
/// How likely the tissue's nuclei are.
pub(crate) const TISSUE_NUCLEI: &str = "tissue_nuclei";
/// The tissue's haematoxylin.
pub(crate) const TISSUE_HAEMATOXYLIN: &str = "tissue_haematoxylin";
/// The tissue's eosin.
pub(crate) const TISSUE_EOSIN: &str = "tissue_eosin";
/// The picture on the slide, and where one is uploaded.
pub(crate) const SAMPLE_IMAGE: &str = "sample_image";
/// The side of the picture's pixels.
pub(crate) const SAMPLE_IMAGE_SCALE: &str = "sample_image_scale";
/// How the picture lies.
pub(crate) const SAMPLE_IMAGE_LAYOUT: &str = "sample_image_layout";
/// The sensor's noise.
pub(crate) const NOISE_LEVEL: &str = "noise_level";
/// Which devices are the simulator's.
pub(crate) const SIMULATED: &str = "simulated";
/// The faults as they show.
pub(crate) const FAULTS: &str = "faults";
/// The stage's truth.
pub(crate) const STAGE_TRUTH: &str = "stage_truth";
/// The camera's truth.
pub(crate) const CAMERA_TRUTH: &str = "camera_truth";
/// Each condition's truth.
pub(crate) const TRUTHS: &str = "truths";
/// Takes the slide off the stage.
pub(crate) const REMOVE_SAMPLE: &str = "remove_sample";
/// Puts it back.
pub(crate) const LOAD_SAMPLE: &str = "load_sample";
/// Shows a fault.
pub(crate) const INJECT: &str = "inject";
/// Undoes what faults can be undone.
pub(crate) const CLEAR: &str = "clear";

/// Its properties, as its definition gives them.
pub(crate) const PROPERTIES: &[&str] = &[
    SAMPLE_TYPE,
    SAMPLE_LOADED,
    BLOB_DENSITY,
    COLOUR,
    REPEATING,
    TISSUE_NUCLEI,
    TISSUE_HAEMATOXYLIN,
    TISSUE_EOSIN,
    SAMPLE_IMAGE,
    SAMPLE_IMAGE_SCALE,
    SAMPLE_IMAGE_LAYOUT,
    NOISE_LEVEL,
    SIMULATED,
    FAULTS,
    STAGE_TRUTH,
    CAMERA_TRUTH,
    TRUTHS,
    names::SETTINGS_UI,
];

/// Its actions, as its definition gives them.
pub(crate) const ACTIONS: &[&str] = &[REMOVE_SAMPLE, LOAD_SAMPLE, INJECT, CLEAR];

/// Which of the host's devices are the simulator's, and so reached by the simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Simulated {
    /// Whether the stage is: its faults and its truth.
    pub stage: bool,
    /// Whether the camera is: its slide, its noise, its faults and its truth.
    pub camera: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `value`, as wide, written as briefly as it reads back: 0.3, not 0.30000001192092896.
fn wide(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

/// The simulated stage beneath `stage`, if it is the simulator's: through a frame, as the
/// server frames it, or as it is.
fn virtual_stage(stage: &dyn Stage) -> Option<&VirtualStage> {
    stage.as_any()?.downcast_ref::<VirtualStage>()
}

/// `camera`, if it is the simulator's.
fn virtual_camera(camera: &dyn Camera) -> Option<&VirtualCamera> {
    camera.as_any()?.downcast_ref::<VirtualCamera>()
}

/// The simulation, served as a Thing.
pub(crate) struct Simulation {
    /// The host's stage, if the simulator's is, or lies beneath it.
    stage: Option<Arc<dyn Stage>>,
    /// The host's camera, if it is the simulator's.
    camera: Option<Arc<dyn Camera>>,
    /// The slide under the camera.
    slide: Mutex<Slide>,
    /// What the camera was told, which it doesn't say.
    told: Mutex<Told>,
    /// The server, once it has started, which says what other Things there are.
    server: OnceLock<Server>,
}

impl Simulation {
    /// The simulation of `host`'s devices: none, if neither its stage nor its camera is the
    /// simulator's. The slide is found as the camera holds it.
    pub(crate) fn of(host: &Host) -> Result<Option<Self>> {
        let devices = host.devices();
        let stage = (devices.stage().ok()).filter(|s| virtual_stage(s.as_ref()).is_some());
        let camera = (devices.camera().ok()).filter(|c| virtual_camera(c.as_ref()).is_some());
        if stage.is_none() && camera.is_none() {
            return Ok(None);
        }
        let held = camera.and_then(|c| virtual_camera(c.as_ref())?.specimen());
        let slide = Slide::found(held)?;
        Ok(Some(Self {
            stage: stage.cloned(),
            camera: camera.cloned(),
            slide: Mutex::new(slide),
            told: Mutex::new(Told::default()),
            server: OnceLock::new(),
        }))
    }

    /// Which devices are the simulator's.
    pub(crate) fn simulated(&self) -> Simulated {
        Simulated {
            stage: self.stage.is_some(),
            camera: self.camera.is_some(),
        }
    }

    /// The simulated stage, if the stage is the simulator's.
    fn stage(&self) -> Option<&VirtualStage> {
        virtual_stage(self.stage.as_deref()?)
    }

    /// The simulated camera, if the camera is the simulator's.
    fn camera(&self) -> Option<&VirtualCamera> {
        virtual_camera(self.camera.as_deref()?)
    }

    /// The simulated stage: [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) if the
    /// stage isn't the simulator's.
    fn simulated_stage(&self) -> Result<&VirtualStage> {
        self.stage().ok_or_else(|| {
            Error::invalid_argument(
                "the stage isn't the simulator's: the simulation can't reach it",
            )
        })
    }

    /// The simulated camera: [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) if the
    /// camera isn't the simulator's.
    fn simulated_camera(&self) -> Result<&VirtualCamera> {
        self.camera().ok_or_else(|| {
            Error::invalid_argument(
                "the camera isn't the simulator's: the simulation can't reach it",
            )
        })
    }

    /// The slide, held.
    fn slide(&self) -> MutexGuard<'_, Slide> {
        lock(&self.slide)
    }

    /// Changes the slide as `change` does, and shows the camera what it holds then, from its
    /// next frame. What `change` refuses changes nothing.
    pub(crate) fn change(&self, change: impl FnOnce(&mut Slide) -> Result<()>) -> Result<()> {
        let camera = self.simulated_camera()?;
        let mut slide = self.slide();
        change(&mut slide)?;
        camera.set_specimen(slide.on_stage());
        Ok(())
    }

    /// The same, as a property's write of `value`.
    fn write(
        &self,
        value: Value,
        change: impl FnOnce(&mut Slide) -> Result<()>,
    ) -> std::result::Result<(), PropertyError> {
        self.change(change)
            .map_err(|e| error::property(e, Some(&value)))
    }

    /// Lays the picture a file's `bytes` hold on the slide, uploaded with `name`, and puts the
    /// slide on the stage: what the slide shows of it.
    pub(crate) fn upload(&self, bytes: &[u8], name: Option<String>) -> Result<PictureInfo> {
        self.simulated_camera()?;
        let picture = Picture::decode(bytes)?;
        let (width, height) = (picture.width(), picture.height());
        let mut shown = None;
        self.change(|slide| {
            slide.upload(picture, name)?;
            shown = slide.picture();
            Ok(())
        })?;
        tracing::info!("a picture of {width} × {height} pixels lies on the simulated slide");
        shown.ok_or_else(|| Error::internal("the picture uploaded isn't on the slide"))
    }

    /// The sensor's noise, if the camera is the simulator's.
    fn noise(&self) -> Option<f64> {
        self.camera().map(|camera| wide(camera.noise()))
    }

    fn set_noise(&self, noise: Option<f64>) -> std::result::Result<(), PropertyError> {
        let value = json!(noise);
        let set = || {
            let noise =
                noise.ok_or_else(|| Error::invalid_argument("give the noise level as a number"))?;
            self.simulated_camera()?.set_noise(noise as f32)
        };
        set().map_err(|e| error::property(e, Some(&value)))
    }

    /// The faults, as they show now.
    pub(crate) fn faults(&self) -> Faults {
        Faults {
            stage: self.stage().map(|stage| {
                let truth = stage.truth();
                StageFaults {
                    connected: truth.connected,
                    state: truth.state.into(),
                    alarm: truth.alarm.map(Into::into),
                }
            }),
            camera: self.camera().map(|camera| {
                let told = *lock(&self.told);
                CameraFaults {
                    connected: told.connected,
                    stalled: told.stalled,
                    lost_frames: camera.lost(),
                }
            }),
        }
    }

    /// Shows the fault `inject` names: the faults as they show then.
    /// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) for a device that isn't the
    /// simulator's, or frames given for a fault that drops none.
    pub(crate) fn inject(&self, inject: &Inject) -> Result<Faults> {
        let frames = inject.frames()?;
        if let Some(fault) = inject.fault.stage() {
            self.simulated_stage()?.inject(fault);
        } else if let Some(fault) = inject.fault.camera(frames) {
            self.tell(self.simulated_camera()?, fault);
        }
        tracing::info!(
            fault = inject.fault.name(),
            "a simulated fault was injected"
        );
        Ok(self.faults())
    }

    /// Reconnects what has gone and resumes a stalled camera: the faults as they show then.
    /// Nothing moves, so a stage in alarm stays so until it is homed.
    pub(crate) fn clear(&self) -> Faults {
        if let Some(stage) = self.stage() {
            // A stage that answers is left as it is.
            stage.inject(StageFault::Reconnect);
        }
        if let Some(camera) = self.camera() {
            for fault in [CameraFault::Reconnect, CameraFault::Resume] {
                self.tell(camera, fault);
            }
        }
        tracing::info!("the simulated faults were cleared");
        self.faults()
    }

    /// Tells `camera` `fault`, and keeps what it was told.
    fn tell(&self, camera: &VirtualCamera, fault: CameraFault) {
        let mut told = lock(&self.told);
        camera.inject(fault);
        *told = told.after(fault);
    }

    /// The stage's truth, if the stage is the simulator's.
    pub(crate) fn stage_truth(&self) -> Option<StageTruthInfo> {
        Some(self.stage()?.truth().into())
    }

    /// The camera's truth, if the camera is the simulator's.
    pub(crate) fn camera_truth(&self) -> Result<Option<CameraTruthInfo>> {
        let Some(camera) = self.camera() else {
            return Ok(None);
        };
        Ok(Some(camera.truth()?.into()))
    }

    /// Each condition's truth, what calibration is to find.
    pub(crate) fn truths(&self) -> Result<Truths> {
        let slide = self.slide();
        Truths::of(self.camera(), self.stage(), &slide)
    }

    /// Whether `affordance` is served: one of this Thing's own, or of a Thing the server
    /// serves.
    fn has(&self, affordance: &Affordance) -> bool {
        match affordance.thing.as_deref() {
            Some(thing) if thing != names::SIMULATION => panels::served(self.server.get(), thing),
            _ => match affordance.kind {
                AffordanceKind::Property => PROPERTIES.contains(&affordance.name.as_str()),
                AffordanceKind::Action => ACTIONS.contains(&affordance.name.as_str()),
            },
        }
    }

    /// The panel, as it is now.
    pub(crate) fn panel(&self) -> Panel {
        panel::panel(self.simulated(), self.slide().picture().as_ref())
    }

    /// The panel, as the Thing serves it: each element bound to what isn't served marked
    /// broken.
    pub(crate) fn served_panel(&self) -> ServedPanel {
        panels::serve(&self.panel(), |a| self.has(a)).0
    }

    /// Keeps `server`, which has started, and logs, once, each affordance the panel binds
    /// that isn't served: it is drawn broken.
    fn begin(&self, server: &Server) {
        let _ = self.server.set(server.clone());
        let (_, missing) = panels::serve(&self.panel(), |a| self.has(a));
        for affordance in missing {
            tracing::warn!(
                thing = names::SIMULATION,
                "`simulation`'s panel binds {affordance}, which isn't served: it is drawn broken"
            );
        }
    }
}

/// A property of the slide's, `get` reading it and `set` writing it.
fn slide_property<V: PropValue>(
    get: impl Fn(&Slide) -> V + Send + Sync + 'static,
    set: impl Fn(&mut Slide, V) -> Result<()> + Send + Sync + 'static,
) -> FunctionalProperty<Simulation, V> {
    FunctionalProperty::<Simulation, V>::blocking_getter(move |t| Ok(get(&t.slide())))
        .blocking_setter(move |t, v: V| {
            let value = serde_json::to_value(&v).unwrap_or(Value::Null);
            t.write(value, |slide| set(slide, v))
        })
}

/// A read-only property whose value `value` gives.
fn read_only<V: PropValue>(
    value: impl Fn(&Simulation) -> V + Send + Sync + 'static,
) -> FunctionalProperty<Simulation, V> {
    FunctionalProperty::<Simulation, V>::blocking_getter(move |t| Ok(value(t))).read_only()
}

/// An action that does `work` off the async threads, taking no lock: the simulation changes
/// the world the instrument sees, beside whatever runs.
fn action<I, O>(
    work: impl Fn(&Simulation, I) -> Result<O> + Send + Sync + Copy + 'static,
) -> Action<Simulation, I, O>
where
    I: serde::de::DeserializeOwned + Serialize + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
{
    Action::new(
        move |t: Arc<Simulation>, ctx: ActionCtx, input: I| async move {
            let done = ctx.blocking(move |_| work(&t, input)).await;
            done.map_err(error::action)
        },
    )
    .global_lock(false)
}

impl Thing for Simulation {
    fn definition() -> ThingDefinition<Self> {
        let sample_type = slide_property(|s| s.kind(), |s, kind: SampleType| s.set_kind(kind)).doc(
            "What lies on the slide.\n\nBlobs, tissue, a picture uploaded to \
                 `sample_image`, clear glass, or a calibration target: a stage micrometer or a \
                 colour chart, whose layout `truths` gives. Each kind keeps its own settings, so \
                 choosing one again brings it back as it was set. It shows from the camera's \
                 next frame.",
        );
        let sample_loaded = read_only(|t| t.slide().loaded()).doc(
            "Whether the slide is on the stage.\n\n`remove_sample` takes it off, so that the \
             camera sees the light alone, and `load_sample` puts it back.",
        );
        let blob_density = slide_property(
            |s| s.blobs().density,
            |s, density: f64| s.set_blobs(|b| b.density = density),
        )
        .unit("1/mm²")
        .constraints(Constraints::new().ge(0.0).le(MOST_DENSITY))
        .doc("How many blobs, on average, per mm².\n\nFrom 0 to 20,000.");
        let colour = slide_property(
            |s| format_colours(&s.blobs().colours),
            |s, text: String| {
                let colours = parse_colours(&text)?;
                s.set_blobs(|b| b.colours = colours)
            },
        )
        .constraints(Constraints::new().pattern(COLOURS_PATTERN))
        .doc(
            "The blobs' colours.\n\nHTML hex colours, separated by semicolons, as \
             `#965aaa; #d278a0`: the light each blob lets through, as 8-bit sRGB over white \
             light. One at least, and 64 at most; each blob takes one.",
        );
        let repeating = slide_property(
            |s| s.blobs().period.is_some(),
            |s, repeats: bool| {
                s.set_blobs(|b| {
                    b.period = repeats.then(|| b.period.unwrap_or(REPEAT_PERIOD_UM));
                })
            },
        )
        .doc(
            "Whether the blobs repeat.\n\nTurned on, they repeat every 2 mm, in x and in y; \
             the camera's settings may start them repeating at another period, kept until \
             this is turned off. Turned off, they never repeat.",
        );
        let stain = |doc: &str, get: fn(&Stain) -> f32, set: fn(&mut Stain, f32)| {
            slide_property(
                move |s| wide(get(&s.tissue().stain)),
                move |s, factor: f64| s.set_tissue(|t| set(&mut t.stain, factor as f32)),
            )
            .constraints(Constraints::new().ge(0.0).le(f64::from(Stain::MOST)))
            .doc(doc)
        };
        let tissue_nuclei = stain(
            "How likely the tissue's nuclei are.\n\nA factor on the model's, from 0, for none, \
             to 4: 1 is the model's own.",
            |s| s.nuclei,
            |s, f| s.nuclei = f,
        );
        let tissue_haematoxylin = stain(
            "How strongly the tissue is stained with haematoxylin.\n\nThe nuclei's darkness, and \
             the faint blue of stroma and glands: a factor on the model's, from 0 to 4.",
            |s| s.haematoxylin,
            |s, f| s.haematoxylin = f,
        );
        let tissue_eosin = stain(
            "How strongly the tissue is stained with eosin.\n\nCytoplasm, collagen, vessels' \
             walls and red cells: a factor on the model's, from 0 to 4.",
            |s| s.eosin,
            |s, f| s.eosin = f,
        );
        let sample_image = read_only(|t| t.slide().picture()).doc(
            "The picture laid on the slide, if there is one.\n\nIts name and size. A picture \
             is uploaded with `PUT` here: the file's bytes, PNG, JPEG or TIFF, of 2²⁵ pixels \
             at most, as the request's body, and its name as the query's `name`, if it is to \
             be shown. It then lies on the slide, as `sample_image_scale` and \
             `sample_image_layout` lay it, and the slide on the stage.",
        );
        let sample_image_scale = slide_property(
            |s| s.pixel(),
            |s, pixel: f64| {
                let layout = s.layout();
                s.set_picture_lay(pixel, layout)
            },
        )
        .unit(units::UM)
        .constraints(Constraints::new().ge(LEAST_PIXEL).le(MOST_PICTURE_PIXEL))
        .doc(
            "The side of the picture's pixels on the slide.\n\nIn µm, from 0.001 to 1,000. A \
             picture the camera started with is laid as its settings say: upload it to lay it \
             otherwise.",
        );
        let sample_image_layout = slide_property(
            |s| s.layout(),
            |s, layout: Layout| {
                let pixel = s.pixel();
                s.set_picture_lay(pixel, layout)
            },
        )
        .doc(
            "How the picture lies on the slide.\n\n`repeat`: side by side across the whole \
             slide, one centred on the origin. `once`: centred on the origin, with clear glass \
             all round it.",
        );
        let noise_level = FunctionalProperty::<Simulation, Option<f64>>::blocking_getter(|t| {
            Ok(t.noise())
        })
        .blocking_setter(|t, noise| t.set_noise(noise))
        .constraints(Constraints::new().ge(0.0).le(f64::from(MOST_NOISE)))
        .doc(
            "How noisy the camera's sensor is.\n\nAs a factor on the model's read noise and dark \
             current, from 0, for none but the light's own, to 10: 1 is the model's. Null if the \
             camera isn't the simulator's.",
        );
        let simulated = read_only(|t| t.simulated()).doc(
            "Which devices are the simulator's.\n\nThe stage's faults and truth, and the \
             camera's slide, noise, faults and truth, are reached only on a device that is.",
        );
        let faults = read_only(|t| t.faults()).doc(
            "The simulated devices' faults, as they show now.\n\nThe stage's connection, its \
             controller's state and its alarm; the camera's connection and stall, as this Thing \
             told it, and the frames it has lost. Null for a device that isn't the \
             simulator's.",
        );
        let stage_truth = read_only(|t| t.stage_truth()).doc(
            "Where the simulated stage truly is.\n\nBeside where it says it is, with its \
             controller's state, in the stage's own coordinates, µm: not the instrument's \
             frame, if the stage is framed. Null if the stage isn't the simulator's.",
        );
        let camera_truth =
            FunctionalProperty::<Simulation, Option<CameraTruthInfo>>::blocking_getter(|t| {
                t.camera_truth().map_err(|e| error::property(e, None))
            })
            .read_only()
            .doc(
                "What a frame of the simulated camera truly sees.\n\nNow, as it is set, where the \
             stage is: the frame on the slide, the objective, the focal plane, the z that puts \
             the specimen in focus, and every nucleus in view, or blob standing for one, in the \
             stage's own coordinates, µm. Null if the camera isn't the simulator's.",
            );
        let truths = FunctionalProperty::<Simulation, Truths>::blocking_getter(|t| {
            t.truths().map_err(|e| error::property(e, None))
        })
        .read_only()
        .doc(
            "Each condition's truth, what calibration is to find.\n\nThe camera's turn and \
             mirror on its mount, its objectives' true magnification and pixel, its \
             vignetting and light's unevenness, its sensor's fixed pattern and crosstalk, the \
             dust on its optics and on the slide, and its focus's drift; each stage axis's end \
             of travel, whether it runs the other way, its creep and its play; the slide's \
             tilt; the calibration target's lines or patches; and how far the stage moves for \
             the image to move a pixel. Each is off unless the devices' settings turn it on. \
             In the stage's own coordinates, µm; null for a device that isn't the \
             simulator's.",
        );
        let settings_ui = read_only(|t| t.served_panel()).doc(
            "The simulation's panel.\n\nThe slide, the camera's noise, and the faults, as the \
             Settings tab draws them: `tetera-ui-api`'s `schema/panel.schema.json`, each element \
             bound to what isn't served marked broken. Nothing here is kept: the camera's and \
             the stage's settings say how the simulator starts.",
        );
        let remove_sample = action(|t, _: NoInput| t.change(|s| s.set_loaded(false))).doc(
            "Takes the slide off the stage.\n\nThe camera sees the light alone, from its \
                 next frame, until `load_sample` puts it back. Done already, it does nothing.",
        );
        let load_sample = action(|t, _: NoInput| t.change(|s| s.set_loaded(true))).doc(
            "Puts the slide back on the stage.\n\nAs `sample_type` and its settings are. Done \
             already, it does nothing.",
        );
        let inject = action(|t, inject: Inject| t.inject(&inject)).doc(
            "Shows a fault.\n\nThe stage's hard limit, disconnection and reconnection come at \
             once, and its stall, refusal and soft limit with its next move; the camera's come \
             at once. It gives the faults as they show then. It takes no lock, so a fault comes \
             beside whatever runs.",
        );
        let clear = action(|t, _: NoInput| Ok(t.clear())).doc(
            "Undoes what faults can be undone without moving anything.\n\nIt reconnects what \
             has gone and resumes a stalled camera, and gives the faults as they show then. A \
             stage in alarm stays so until it is homed, through the `stage` Thing's `home`; a \
             fault waiting for the stage's next move, or frames still to drop, stay too.",
        );
        ThingDefinition::new("Simulation")
            .description(
                "The simulated instrument's controls: what lies on the slide under the simulated \
                 camera, how noisy its sensor is, faults on demand, and the ground truth to \
                 measure against. Nothing here takes the instrument lock, and nothing is kept: \
                 the simulated devices' own settings say how they start.",
            )
            .property(SAMPLE_TYPE, sample_type)
            .property(SAMPLE_LOADED, sample_loaded)
            .property(BLOB_DENSITY, blob_density)
            .property(COLOUR, colour)
            .property(REPEATING, repeating)
            .property(TISSUE_NUCLEI, tissue_nuclei)
            .property(TISSUE_HAEMATOXYLIN, tissue_haematoxylin)
            .property(TISSUE_EOSIN, tissue_eosin)
            .property(SAMPLE_IMAGE, sample_image)
            .property(SAMPLE_IMAGE_SCALE, sample_image_scale)
            .property(SAMPLE_IMAGE_LAYOUT, sample_image_layout)
            .property(NOISE_LEVEL, noise_level)
            .property(SIMULATED, simulated)
            .property(FAULTS, faults)
            .property(STAGE_TRUTH, stage_truth)
            .property(CAMERA_TRUTH, camera_truth)
            .property(TRUTHS, truths)
            .property(names::SETTINGS_UI, settings_ui)
            .action(REMOVE_SAMPLE, remove_sample)
            .action(LOAD_SAMPLE, load_sample)
            .action(INJECT, inject)
            .action(CLEAR, clear)
            .endpoint(upload::endpoint())
    }

    fn start(self: Arc<Self>, ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let server = ctx.server().clone();
        async move {
            tokio::task::spawn_blocking(move || self.begin(&server)).await?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faults::{Controller, Fault};
    use crate::slide::SampleType;
    use teta_wot::prelude::ThingServer;
    use teta_wot::server::HttpOptions;
    use tetera_api_core::API_PREFIX;
    use tetera_core::{Clock, ErrorKind, StagePos};
    use tetera_ext_api::Registrar;
    use tetera_ext_api::hal::CameraEvent;
    use tetera_ext_api::job::FakeJobService;
    use tetera_ext_api::ui::{Button, Toggle};
    use tetera_ext_api::workflow::Device;
    use tetera_ext_api::workflow::fake::FakeInstrument;
    use tetera_sim_camera::{Rig, SimCameraSettings};
    use tetera_sim_sample::{Kind, SlideImage};
    use tetera_sim_stage::VirtualStageConfig;

    /// A host whose stage, camera, or both, are the simulator's, the rest the HAL's fakes, on
    /// a manual clock.
    struct Bench {
        stage: Arc<VirtualStage>,
        camera: Arc<VirtualCamera>,
        host: Host,
    }

    impl Bench {
        fn new(stage: bool, camera: bool) -> Self {
            Self::with(stage, camera, &SimCameraSettings::default())
        }

        fn with(stage: bool, camera: bool, settings: &SimCameraSettings) -> Self {
            Self::made(stage, camera, VirtualStageConfig::default(), settings)
        }

        /// Its stage made as `config` says, its camera as `settings` do.
        fn made(
            stage: bool,
            camera: bool,
            config: VirtualStageConfig,
            settings: &SimCameraSettings,
        ) -> Self {
            let fakes = FakeInstrument::new();
            let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
            let simulated = Arc::new(VirtualStage::new(clock.clone(), config).unwrap());
            let imaging = Arc::new(
                VirtualCamera::new(clock.clone(), Rig::stage(simulated.clone()), settings).unwrap(),
            );
            let mut devices = fakes.devices();
            if stage {
                devices.fit(Device::Stage(simulated.clone()));
            }
            if camera {
                devices.fit(Device::Camera(imaging.clone()));
            }
            let instrument = fakes.instrument().with_devices(devices);
            let jobs = Arc::new(FakeJobService::new(clock.clone()));
            let host = Host::builder(Arc::new(Registrar::new()), instrument, jobs, clock).build();
            Bench {
                stage: simulated,
                camera: imaging,
                host,
            }
        }

        fn simulation(&self) -> Simulation {
            Simulation::of(&self.host).unwrap().expect("a simulation")
        }
    }

    /// The kind of what the camera sees: none, with the slide off the stage.
    fn seen(camera: &VirtualCamera) -> Option<Kind> {
        camera.specimen().map(|s| s.kind())
    }

    /// What the camera has said of its connection since `events` was taken.
    fn said(events: &std::sync::mpsc::Receiver<CameraEvent>) -> Vec<&'static str> {
        (events.try_iter())
            .filter_map(|e| match e {
                CameraEvent::Disconnected { .. } => Some("disconnected"),
                CameraEvent::Reconnected { .. } => Some("reconnected"),
                _ => None,
            })
            .collect()
    }

    /// A JPEG of `w` × `h` pixels, all of `colour`.
    fn jpeg(w: u32, h: u32, colour: [u8; 3]) -> Vec<u8> {
        let samples = colour.repeat((w * h) as usize);
        let pixels = tetera_jpeg::Pixels::rgb(&samples, w, h, 3 * w as usize).unwrap();
        let options = tetera_jpeg::Options::new(95, tetera_jpeg::Subsampling::S444).unwrap();
        tetera_jpeg::encode(pixels, options).unwrap()
    }

    #[test]
    fn it_is_served_over_the_simulators_devices_alone() {
        for (stage, camera) in [(true, true), (true, false), (false, true)] {
            let bench = Bench::new(stage, camera);
            assert_eq!(crate::things(&bench.host).names(), [names::SIMULATION]);
            let simulated = bench.simulation().simulated();
            assert_eq!((simulated.stage, simulated.camera), (stage, camera));
        }
        // The HAL's fakes alone: nothing to simulate.
        let fakes = Bench::new(false, false);
        assert!(crate::things(&fakes.host).is_empty());
        assert!(Simulation::of(&fakes.host).unwrap().is_none());
    }

    #[test]
    fn choosing_a_sample_shows_the_camera_another_specimen() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        assert_eq!(seen(&bench.camera), Some(Kind::Blobs));
        for (kind, shown) in [
            (SampleType::Tissue, Kind::Tissue),
            (SampleType::Glass, Kind::Glass),
            (SampleType::Blobs, Kind::Blobs),
        ] {
            simulation.change(|s| s.set_kind(kind)).unwrap();
            assert_eq!(seen(&bench.camera), Some(shown));
            assert_eq!(simulation.slide().kind(), kind);
        }
        // Its settings, as the camera's specimen has them.
        simulation
            .change(|s| s.set_blobs(|b| b.density = 900.0))
            .unwrap();
        let specimen = bench.camera.specimen().unwrap();
        let blobs = specimen.as_any().downcast_ref::<tetera_sim_sample::Blobs>();
        assert_eq!(blobs.unwrap().config().density, 900.0);
        // A picture before one is uploaded: refused, and the blobs stay.
        let e = simulation
            .change(|s| s.set_kind(SampleType::Image))
            .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert_eq!(seen(&bench.camera), Some(Kind::Blobs));
    }

    #[test]
    fn the_slide_starts_as_the_camera_holds_it() {
        let settings = SimCameraSettings {
            specimen: tetera_sim_sample::SpecimenConfig::Glass(Default::default()),
            ..SimCameraSettings::default()
        };
        let bench = Bench::with(true, true, &settings);
        let simulation = bench.simulation();
        assert_eq!(simulation.slide().kind(), SampleType::Glass);
        assert!(simulation.slide().loaded());
    }

    #[test]
    fn removing_the_sample_leaves_the_light_alone_until_it_is_loaded() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        let held = bench.camera.specimen().unwrap();
        simulation.change(|s| s.set_loaded(false)).unwrap();
        assert_eq!(seen(&bench.camera), None);
        // Done already, it does nothing.
        simulation.change(|s| s.set_loaded(false)).unwrap();
        // Changed while it is off, the slide stays off, and comes back as it was changed.
        simulation
            .change(|s| s.set_kind(SampleType::Tissue))
            .unwrap();
        assert_eq!(seen(&bench.camera), None);
        simulation
            .change(|s| s.set_kind(SampleType::Blobs))
            .unwrap();
        simulation.change(|s| s.set_loaded(true)).unwrap();
        assert_eq!(seen(&bench.camera), Some(Kind::Blobs));
        // The blobs were built again; untouched, the very same comes back.
        assert!(!Arc::ptr_eq(&bench.camera.specimen().unwrap(), &held));
        let back = bench.camera.specimen().unwrap();
        simulation.change(|s| s.set_loaded(false)).unwrap();
        simulation.change(|s| s.set_loaded(true)).unwrap();
        assert!(Arc::ptr_eq(&bench.camera.specimen().unwrap(), &back));
    }

    #[test]
    fn an_uploaded_picture_lies_on_the_slide() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        simulation.change(|s| s.set_loaded(false)).unwrap();
        let shown = simulation
            .upload(&jpeg(48, 32, [40, 200, 60]), Some("green.jpg".into()))
            .unwrap();
        assert_eq!((shown.width, shown.height), (48, 32));
        assert_eq!(shown.name.as_deref(), Some("green.jpg"));
        let specimen = bench.camera.specimen().expect("back on the stage");
        let image = specimen.as_any().downcast_ref::<SlideImage>().unwrap();
        assert_eq!(image.size(), (48, 32));
        assert_eq!(simulation.slide().kind(), SampleType::Image);
        // What isn't a picture is refused, and the picture stays.
        for wrong in [&b""[..], b"not a picture", &jpeg(8, 8, [0, 0, 0])[..20]] {
            let e = simulation.upload(wrong, None).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{e}");
        }
        assert!(Arc::ptr_eq(&bench.camera.specimen().unwrap(), &specimen));
    }

    #[test]
    fn the_camera_disconnects_and_comes_back_cleanly_again_and_again() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        let events = bench.camera.subscribe();
        let disconnect = Inject {
            fault: Fault::CameraDisconnect,
            frames: None,
        };
        for _ in 0..3 {
            let faults = simulation.inject(&disconnect).unwrap();
            assert!(!faults.camera.unwrap().connected);
            // Said once, however often it is told.
            simulation.inject(&disconnect).unwrap();
            assert_eq!(said(&events), ["disconnected"]);
            let e = bench.camera.configure(&bench.camera.config()).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::Hardware);
            let cleared = simulation.clear();
            assert!(cleared.camera.unwrap().connected);
            assert_eq!(said(&events), ["reconnected"]);
            bench.camera.configure(&bench.camera.config()).unwrap();
        }
        // Cleared with nothing to clear, it says nothing.
        simulation.clear();
        assert_eq!(said(&events), Vec::<&str>::new());
    }

    #[test]
    fn the_cameras_stall_and_dropped_frames_show_as_told() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        let inject = |fault, frames| simulation.inject(&Inject { fault, frames });
        let stalled = inject(Fault::CameraStall, None).unwrap().camera.unwrap();
        assert!(stalled.stalled && stalled.connected);
        let resumed = inject(Fault::CameraResume, None).unwrap().camera.unwrap();
        assert!(!resumed.stalled);
        inject(Fault::CameraDropFrames, Some(3)).unwrap();
        let e = inject(Fault::CameraStall, Some(3)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        inject(Fault::CameraStall, None).unwrap();
        assert!(!simulation.clear().camera.unwrap().stalled);
        assert_eq!(
            simulation.faults().camera.unwrap().lost_frames,
            0,
            "none streamed"
        );
    }

    #[test]
    fn the_stage_faults_and_clearing_leaves_an_alarm_until_it_is_homed() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        let inject = |fault| {
            simulation.inject(&Inject {
                fault,
                frames: None,
            })
        };
        let at_rest = simulation.faults().stage.unwrap();
        assert!(at_rest.connected && at_rest.alarm.is_none());
        assert_eq!(at_rest.state, Controller::Idle);

        let hit = inject(Fault::StageHardLimit).unwrap().stage.unwrap();
        assert_eq!(
            (hit.state, hit.alarm.map(|a| a.code)),
            (Controller::Alarm, Some(1))
        );
        // Clearing moves nothing: the alarm stays.
        let still = simulation.clear().stage.unwrap();
        assert_eq!(still.alarm.as_ref().map(|a| a.code), Some(1));

        let gone = inject(Fault::StageDisconnect).unwrap().stage.unwrap();
        assert!(!gone.connected);
        let back = simulation.clear().stage.unwrap();
        assert!(back.connected);
        assert_eq!(
            back.alarm.as_ref().map(|a| a.code),
            Some(11),
            "it must be homed"
        );
        // A fault for its next move is armed: nothing shows until it moves.
        assert_eq!(inject(Fault::StageStall).unwrap().stage.unwrap(), back);
    }

    #[test]
    fn a_device_that_isnt_the_simulators_is_refused_saying_why() {
        let stage_alone = Bench::new(true, false);
        let simulation = stage_alone.simulation();
        let e = simulation
            .change(|s| s.set_kind(SampleType::Tissue))
            .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        assert!(
            e.to_string().contains("camera isn't the simulator's"),
            "{e}"
        );
        let e = simulation
            .inject(&Inject {
                fault: Fault::CameraDisconnect,
                frames: None,
            })
            .unwrap_err();
        assert!(
            e.to_string().contains("camera isn't the simulator's"),
            "{e}"
        );
        assert!(simulation.upload(&jpeg(8, 8, [1, 2, 3]), None).is_err());
        assert_eq!(simulation.noise(), None);
        assert!(simulation.camera_truth().unwrap().is_none());
        assert!(simulation.faults().camera.is_none());
        assert!(simulation.stage_truth().is_some());
        // Its own camera's specimen is left alone.
        assert_eq!(seen(&stage_alone.camera), Some(Kind::Blobs));

        let camera_alone = Bench::new(false, true);
        let simulation = camera_alone.simulation();
        let e = simulation
            .inject(&Inject {
                fault: Fault::StageHardLimit,
                frames: None,
            })
            .unwrap_err();
        assert!(e.to_string().contains("stage isn't the simulator's"), "{e}");
        assert!(simulation.stage_truth().is_none() && simulation.faults().stage.is_none());
        assert!(camera_alone.stage.truth().alarm.is_none(), "untouched");
        simulation.clear();
    }

    #[test]
    fn the_noise_is_the_cameras() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        assert_eq!(simulation.noise(), Some(wide(bench.camera.noise())));
        simulation.set_noise(Some(0.3)).unwrap();
        assert_eq!(bench.camera.noise(), 0.3);
        assert_eq!(
            simulation.noise(),
            Some(0.3),
            "as written, not as an f32 widens"
        );
        assert!(simulation.set_noise(Some(10.5)).is_err());
        assert!(simulation.set_noise(None).is_err());
        assert_eq!(bench.camera.noise(), 0.3);
    }

    #[test]
    fn the_truth_is_the_simulators_in_the_stages_own_coordinates() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        let stage = simulation.stage_truth().unwrap();
        let truth = bench.stage.truth();
        assert_eq!(
            (stage.position, stage.reported),
            (truth.position, truth.reported)
        );
        assert_eq!(stage.state, Controller::Idle);
        assert!(stage.connected && stage.alarm.is_none());

        let field = simulation.camera_truth().unwrap().unwrap();
        let theirs = bench.camera.truth().unwrap();
        assert_eq!(field.focal_plane, theirs.focal_plane);
        assert_eq!(field.in_focus_z, theirs.in_focus_z);
        assert_eq!(field.view.origin, theirs.view.origin);
        assert_eq!((field.view.width, field.view.height), (1600, 1200));
        assert_eq!(field.stage, StagePos::default());
        // Each blob stands for a nucleus; a section has its own; glass has none.
        let count = |simulation: &Simulation| simulation.camera_truth().unwrap().unwrap().nuclei;
        assert_eq!(field.nuclei.len(), theirs.nuclei.len());
        assert!(!field.nuclei.is_empty());
        simulation
            .change(|s| s.set_kind(SampleType::Tissue))
            .unwrap();
        let tissue = count(&simulation);
        assert_eq!(tissue.len(), bench.camera.truth().unwrap().nuclei.len());
        assert!(!tissue.is_empty());
        assert_eq!(
            tissue[0].centre,
            bench.camera.truth().unwrap().nuclei[0].centre
        );
        simulation
            .change(|s| s.set_kind(SampleType::Glass))
            .unwrap();
        assert!(count(&simulation).is_empty());
        // As JSON: positions in µm, by name.
        let json = serde_json::to_value(&stage).unwrap();
        assert_eq!(json["position"], json!({"x": 0.0, "y": 0.0, "z": 0.0}));
        assert_eq!(json["state"], "idle");
    }

    #[test]
    fn its_names_are_its_descriptions_so_its_panel_binds_what_it_serves() {
        let bench = Bench::new(true, true);
        let server = crate::things(&bench.host)
            .add_to(ThingServer::builder().api_prefix(API_PREFIX))
            .build()
            .unwrap();
        let options = HttpOptions {
            api_prefix: API_PREFIX.to_owned(),
            ..HttpOptions::default()
        };
        let base = "http://localhost:5000/";
        let td = teta_wot::server::thing_description(
            server.runtime(),
            names::SIMULATION,
            base,
            &options,
        )
        .unwrap();
        let named = |of: &str| -> Vec<String> {
            let mut names: Vec<String> = td[of].as_object().unwrap().keys().cloned().collect();
            names.sort();
            names
        };
        let sorted = |names: &[&str]| -> Vec<String> {
            let mut names: Vec<String> = names.iter().map(|&n| n.to_owned()).collect();
            names.sort();
            names
        };
        assert_eq!(named("properties"), sorted(PROPERTIES));
        assert_eq!(named("actions"), sorted(ACTIONS));
        // So the panel binds nothing it lacks, and what it lacks would show; another Thing's
        // is taken to be served until the server says.
        let simulation = bench.simulation();
        let (_, missing) = panels::serve(&simulation.panel(), |a| simulation.has(a));
        assert!(missing.is_empty(), "{missing:?}");
        let wrong = Panel::new(vec![
            Toggle::new("sample_colour", "Coloured").into(),
            Button::new("drop", "Drop").into(),
            Button::new("home", "Home").on(names::STAGE).into(),
        ]);
        let (_, missing) = panels::serve(&wrong, |a| simulation.has(a));
        let missing: Vec<String> = missing.iter().map(ToString::to_string).collect();
        assert_eq!(missing, ["the property sample_colour", "the action drop"]);
    }

    #[test]
    fn each_conditions_truth_is_off_on_the_defaults() {
        let bench = Bench::new(true, true);
        let truths = bench.simulation().truths().unwrap();
        let camera = truths.camera.unwrap();
        assert_eq!(
            (camera.mount_rotation_deg, camera.mount_flipped),
            (0.0, false)
        );
        assert_eq!(
            (camera.magnification_factor, camera.magnification),
            (1.0, Some(10.0))
        );
        assert!((camera.pixel - 0.24).abs() < 1e-12);
        assert_eq!(camera.crosstalk, tetera_sim_camera::sensor::IDENTITY);
        assert_eq!(camera.fixed_pattern.offset_e, 0.0);
        assert!(camera.optics_dust.is_empty() && camera.slide_dust.is_empty());
        assert_eq!((camera.focus_drift_um_min, camera.focus_drift), (0.0, 0.0));
        let light = tetera_sim_camera::light::Light::default();
        assert_eq!(camera.light_unevenness, light.unevenness);
        let stage = truths.stage.unwrap();
        assert_eq!(stage.len(), 3);
        assert!(
            stage
                .iter()
                .all(|a| a.end.is_none() && !a.reversed && a.creep_um_min == 0.0)
        );
        assert_eq!(truths.surface, Some(tetera_sim_sample::Surface::FLAT));
        assert_eq!(truths.target, None, "blobs");
        let m = truths.image_to_stage.unwrap();
        assert!((m[0][0] + 0.24).abs() < 1e-12 && (m[1][1] + 0.24).abs() < 1e-12);
        assert!(m[0][1].abs() < 1e-15 && m[1][0].abs() < 1e-15);
        // A device that isn't the simulator's has none.
        let alone = Bench::new(true, false).simulation().truths().unwrap();
        assert!(
            alone.camera.is_none() && alone.surface.is_none() && alone.image_to_stage.is_none()
        );
        assert!(alone.stage.is_some());
        let alone = Bench::new(false, true).simulation().truths().unwrap();
        assert!(alone.stage.is_none() && alone.camera.is_some());
    }

    #[test]
    fn each_condition_turned_on_says_its_truth() {
        let settings = SimCameraSettings {
            mount_rotation_deg: 30.0,
            mount_flipped: true,
            magnification_factor: 0.988,
            fixed_offset_e: 3.0,
            fixed_response: 0.01,
            hot_fraction: 2e-4,
            crosstalk: tetera_sim_camera::provider::COLOUR_SENSOR,
            optics_dust: 4,
            slide_dust_per_mm2: 100.0,
            focus_drift_um_min: 1.5,
            vignetting: 0.3,
            light_unevenness: 0.2,
            specimen: tetera_sim_sample::SpecimenConfig::Glass(tetera_sim_sample::GlassConfig {
                surface: tetera_sim_sample::Surface {
                    tilt: [5.0, -2.0],
                    ..tetera_sim_sample::Surface::FLAT
                },
            }),
            ..SimCameraSettings::default()
        };
        let mut config = VirtualStageConfig::default();
        config.axes[0].reversed = true;
        config.axes[1].end = Some(tetera_ext_api::hal::span::Span {
            min: -5_000.0,
            max: 5_000.0,
        });
        config.axes[2].creep_um_min = -0.25;
        config.axes[2].play_um = 2.0;
        let bench = Bench::made(true, true, config, &settings);
        let simulation = bench.simulation();
        let truths = simulation.truths().unwrap();
        let camera = truths.camera.unwrap();
        assert_eq!(
            (camera.mount_rotation_deg, camera.mount_flipped),
            (30.0, true)
        );
        assert_eq!(camera.magnification_factor, 0.988);
        let p = 0.24 / 0.988;
        assert!((camera.pixel - p).abs() < 1e-12, "{}", camera.pixel);
        assert_eq!((camera.vignetting, camera.light_unevenness), (0.3, 0.2));
        assert_eq!(
            (
                camera.fixed_pattern.offset_e,
                camera.fixed_pattern.hot_fraction
            ),
            (3.0, 2e-4)
        );
        assert_eq!(camera.crosstalk, tetera_sim_camera::provider::COLOUR_SENSOR);
        assert_eq!(camera.optics_dust.len(), 4);
        assert_eq!(camera.slide_dust_per_mm2, 100.0);
        assert_eq!(camera.focus_drift_um_min, 1.5);
        let surface = truths.surface.unwrap();
        assert_eq!(surface.tilt, [5.0, -2.0]);
        let stage = truths.stage.unwrap();
        assert!(stage[0].reversed && !stage[1].reversed);
        assert_eq!(
            stage[1].end.map(|e| (e.min, e.max)),
            Some((-5_000.0, 5_000.0))
        );
        assert_eq!((stage[2].creep_um_min, stage[2].play_um), (-0.25, 2.0));
        // The image's pixel to the stage's move: −p·D·R(30°)·F, x running the other way, D
        // diag(−1, 1), and F mirroring the columns, diag(−1, 1): −p·[[cos, sin], [−sin, cos]].
        let (sin, cos) = 30f64.to_radians().sin_cos();
        let want = [[-p * cos, -p * sin], [p * sin, -p * cos]];
        let m = truths.image_to_stage.unwrap();
        for r in 0..2 {
            for c in 0..2 {
                assert!(
                    (m[r][c] - want[r][c]).abs() < 1e-12,
                    "{m:?} against {want:?}"
                );
            }
        }
        // As JSON, by name.
        let json = serde_json::to_value(simulation.truths().unwrap()).unwrap();
        assert_eq!(json["stage"][1]["axis"], "y");
        assert_eq!(
            json["stage"][1]["end"],
            json!({"min": -5000.0, "max": 5000.0})
        );
        assert_eq!(json["camera"]["mount_flipped"], true);
    }

    #[test]
    fn the_targets_lie_on_the_slide_and_their_truths_say_where_their_lines_and_patches_are() {
        let bench = Bench::new(true, true);
        let simulation = bench.simulation();
        simulation
            .change(|s| s.set_kind(SampleType::Micrometer))
            .unwrap();
        assert_eq!(seen(&bench.camera), Some(Kind::Micrometer));
        let target = simulation.truths().unwrap().target.unwrap();
        assert_eq!(target.kind, SampleType::Micrometer);
        let lines = target.lines.unwrap();
        assert_eq!(
            (lines.pitch, lines.width, lines.reach),
            (10.0, 1.0, 1_000.0)
        );
        assert!(target.patches.is_empty());
        simulation
            .change(|s| s.set_kind(SampleType::ColourChart))
            .unwrap();
        assert_eq!(seen(&bench.camera), Some(Kind::ColourChart));
        let chart = simulation.truths().unwrap().target.unwrap();
        assert_eq!((chart.kind, &chart.lines), (SampleType::ColourChart, &None));
        assert_eq!(chart.patches.len(), 24);
        let (first, last) = (&chart.patches[0], &chart.patches[23]);
        assert_eq!(
            (first.column, first.row, last.column, last.row),
            (0, 0, 5, 3)
        );
        assert_eq!(
            first.centre,
            tetera_sim_sample::targets::patch_centre([0.0, 0.0], 0, 0)
        );
        assert_eq!(last.transmittance, tetera_sim_sample::targets::CHART[23]);
        // Each patch's middle is where the chart draws its colour.
        let specimen = bench.camera.specimen().unwrap();
        let drawn = specimen
            .as_any()
            .downcast_ref::<tetera_sim_sample::Target>()
            .unwrap();
        for patch in &chart.patches {
            let t = drawn.transmittance(patch.centre.x, patch.centre.y, 0.0);
            for (seen, said) in t.iter().zip(patch.transmittance) {
                assert!(
                    (seen - said).abs() < 1e-6,
                    "({}, {})",
                    patch.column,
                    patch.row
                );
            }
        }
        // Off the stage, the slide still holds it.
        simulation.change(|s| s.set_loaded(false)).unwrap();
        assert!(simulation.truths().unwrap().target.is_some());
        // As JSON, by name.
        let json = serde_json::to_value(&chart).unwrap();
        assert_eq!(json["kind"], "colour_chart");
    }
}
