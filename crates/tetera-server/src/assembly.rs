//! The assembly (ADR-0015): every crate's entry point, called in order, once, at start.
//!
//! 1. The settings store, `tetera_api_system::settings`; the calibration sets in the data
//!    root's `calibration`, `tetera_store::calibration::open`; and the ISP over them,
//!    `tetera_nodes_isp::Isp` (ADR-0039).
//! 2. A [`Registrar`], with every built-in extension installed: the device providers, the
//!    pipeline's glue nodes and the stock nodes, the workflows, and the samples when the
//!    server is built with `samples`; then the ISP's nodes and workflows, as
//!    `tetera.nodes-isp`, and the scans and their stitching, as `tetera.wf-scan` and
//!    `tetera.stitch`, each over the calibration sets. One that is refused stops the server. Then the packages installed
//!    in the data root's `extensions`, by `tetera_ext_host::load` (P2.09), Python's through a
//!    `tetera_ext_python::Python` (P2.11b): one that is refused or fails is kept with why,
//!    and the server starts all the same. Then the compute backend,
//!    `tetera_compute::Compute::detect`, or the CPU alone as the OpenAPI document is made
//!    ([`host_with`]).
//! 3. The devices the configuration names, in [`Role::ORDER`], each from its provider with
//!    its settings from the store. One that can't be made leaves its role empty: it is
//!    logged as an error, and its [`Slot`] says why.
//! 4. The job service, `tetera_jobs::open`, and the store, `tetera_store::open`.
//! 5. The pipeline's engine, `tetera_pipeline::Engine::new`, over the nodes registered,
//!    and the acquisition, `tetera_acquire::Acquisition::start`, on the camera, its
//!    previews made by the stock nodes' recipe, `tetera_nodes_stock::preview::recipe`
//!    (ADR-0023), with the ISP's steps put in by `tetera_nodes_isp::Isp::preview`.
//! 6. The [`Instrument`] and the [`Host`], with the acquisition, the engine, the backend,
//!    the [`Logs`], where the server listens, [`Listening`], the packages and Python, the
//!    configuration's `[power]`, the calibration sets and the ISP, among its services.
//! 7. Each API crate's `things(&host)`, and a teta-wot server of them all, under
//!    [`API_PREFIX`], with who may call them as the configuration's `[network]` says
//!    ([`Network`]): a Thing's name that two crates give is refused, naming both. The app's
//!    routes, when it is built, are at the root, beside teta-wot's own pages.

use crate::API_TITLE;
use crate::config::{self, Config, Folders};
use crate::logging::TracingLog;
use crate::network::Network;
use crate::web::{self, WebRoot};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use teta_wot::server::{HttpOptions, ThingServer};
use tetera_acquire::{Acquisition, Shape};
use tetera_api_core::{API_PREFIX, Backend, Host, Slot, ThingSet};
use tetera_api_devices::frame::{FramedStage, StageFrame};
use tetera_api_system::{Listening, Logs};
use tetera_compute::Compute;
use tetera_ext_api::core::{Clock, Error, Result};
use tetera_ext_api::devices::Setup;
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::SettingsStore;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Role};
use tetera_ext_api::{About, Registrar, extension};
use tetera_ext_python::Python;
use tetera_nodes_isp::Isp;
use tetera_pipeline::Engine;

/// A crate's entry point: what it registers.
pub type Register = fn(&mut Registrar) -> Result<()>;

/// An extension built into the server: who it is, and its entry point.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    /// Its ID, in reverse DNS: `tetera.sim-camera`.
    pub id: &'static str,
    /// Its name, for people.
    pub name: &'static str,
    /// Its crate's `register`.
    pub register: Register,
}

/// The extensions built into the server, in the order they are installed: the device
/// providers, the simulated ones and M2's; the pipeline's glue nodes and the stock nodes;
/// M3's workflows, and M4's sequences, which register nothing until P4.06; then the samples,
/// if it is built with them. The ISP comes after them, and M4's scans and stitching, each
/// installed by [`host_with`] over the calibration sets; and the capture workflow after it
/// all, once the acquisition it takes its frames through has started.
pub fn builtins() -> Vec<Builtin> {
    let first_party = [
        Builtin {
            id: "tetera.sim-stage",
            name: "The simulated stage",
            register: tetera_sim_stage::register,
        },
        Builtin {
            id: "tetera.sim-camera",
            name: "The simulated camera",
            register: tetera_sim_camera::register,
        },
        Builtin {
            id: "tetera.grbl",
            name: "The grblHAL stage",
            register: tetera_grbl::register,
        },
        Builtin {
            id: "tetera.pylon",
            name: "Basler's cameras, through pylon",
            register: tetera_pylon::register,
        },
        Builtin {
            id: "tetera.vimba",
            name: "Allied Vision's cameras, through Vimba X",
            register: tetera_vimba::register,
        },
        Builtin {
            id: "tetera.tucsen",
            name: "Tucsen's cameras",
            register: tetera_tucsen::register,
        },
        Builtin {
            id: "tetera.pipeline",
            name: "The pipeline's glue nodes",
            register: tetera_pipeline::register,
        },
        Builtin {
            id: "tetera.nodes-stock",
            name: "The stock nodes",
            register: tetera_nodes_stock::register,
        },
        Builtin {
            id: tetera_wf_autofocus::EXTENSION,
            name: "Autofocus and z-stacks",
            register: tetera_wf_autofocus::register,
        },
        Builtin {
            id: tetera_wf_calibration::EXTENSION,
            name: "The camera's calibration, the background and the camera–stage mapping",
            register: tetera_wf_calibration::register,
        },
        Builtin {
            id: tetera_wf_stage::EXTENSION,
            name: "The stage measured",
            register: tetera_wf_stage::register,
        },
        Builtin {
            id: tetera_wf_sequence::EXTENSION,
            name: "Sequences",
            register: tetera_wf_sequence::register,
        },
    ];
    let mut builtins = first_party.to_vec();
    builtins.extend(samples());
    builtins
}

/// The sample extensions (P1.29), with the feature `samples`.
#[cfg(feature = "samples")]
fn samples() -> Vec<Builtin> {
    vec![
        Builtin {
            id: "org.tetera.samples.invert",
            name: "Invert, a sample node",
            register: ext_invert::register,
        },
        Builtin {
            id: "org.tetera.samples.spiral-scan",
            name: "Spiral scan, a sample workflow",
            register: ext_spiral_scan::register,
        },
    ]
}

/// The sample extensions: none, without the feature `samples`.
#[cfg(not(feature = "samples"))]
fn samples() -> Vec<Builtin> {
    Vec::new()
}

/// The server's version, which its built-in extensions take as theirs.
pub fn version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the workspace's version is semver")
}

/// A registrar with `builtins` installed, in order: the first refused is the error, which
/// names it.
pub fn registrar(builtins: &[Builtin]) -> Result<Registrar> {
    let mut registrar = Registrar::new();
    for builtin in builtins {
        let about = About::new(builtin.id, builtin.name, version());
        registrar.install(&extension::from_fn(about, builtin.register))?;
    }
    Ok(registrar)
}

/// The devices `kinds` names, made in [`Role::ORDER`] by the providers `registrar` holds,
/// each with its settings from `settings` and its time from `clock`: the devices made, and
/// what came of each role named. A device that can't be made leaves its role empty, logged
/// as an error.
pub fn devices(
    registrar: &Registrar,
    kinds: &config::Devices,
    settings: &dyn SettingsStore,
    clock: &Arc<dyn Clock>,
) -> (Devices, Vec<Slot>) {
    let mut made = Devices::new();
    let mut slots = Vec::new();
    for (role, kind) in kinds.named() {
        match device(registrar, role, kind, settings, clock, &made) {
            Ok(device) => {
                tracing::info!(%role, kind, "the device was made");
                made.fit(device);
                slots.push(Slot::made(role, kind));
            }
            Err(e) => {
                tracing::error!(%role, kind, error = %e, "the device wasn't made: its role is empty");
                slots.push(Slot::missing(role, kind, e.to_string()));
            }
        }
    }
    (made, slots)
}

/// The device of `kind`, for `role`, made after `made`.
fn device(
    registrar: &Registrar,
    role: Role,
    kind: &str,
    settings: &dyn SettingsStore,
    clock: &Arc<dyn Clock>,
    made: &Devices,
) -> Result<Device> {
    let registered = (registrar.devices().get(kind))
        .ok_or_else(|| Error::not_found(format!("no device `{kind}` is registered")))?;
    let descriptor = registered.item.descriptor();
    if descriptor.role != role {
        return Err(Error::invalid_argument(format!(
            "`{kind}` is a {}, not a {role}",
            descriptor.role
        )));
    }
    let values = (registered.item.settings()).read(settings, &descriptor.owner()?)?;
    let setup = Setup::new(clock.clone(), values, made);
    registrar.devices().create(kind, &setup)
}

/// The host of the instrument `config` describes, its files in `folders`, its time from
/// `clock`, with `logs` and `listening`, where the server listens, among its services, on
/// the compute backend this machine has. Its stage counts in the frame among its services,
/// which the `stage` Thing sets.
pub fn host(
    config: &Config,
    folders: &Folders,
    clock: Arc<dyn Clock>,
    logs: Arc<Logs>,
    listening: Arc<Listening>,
) -> Result<Host> {
    host_with(config, folders, clock, logs, listening, Compute::detect)
}

/// [`host`], its compute backend made by `compute` from the folder its kernels are kept in:
/// [`Compute::detect`] to serve, or the CPU alone to make the OpenAPI document.
pub fn host_with(
    config: &Config,
    folders: &Folders,
    clock: Arc<dyn Clock>,
    logs: Arc<Logs>,
    listening: Arc<Listening>,
    compute: impl FnOnce(&Path) -> Result<Compute>,
) -> Result<Host> {
    std::fs::create_dir_all(&folders.root).map_err(|e| {
        Error::internal(format!(
            "the data root {} can't be made: {e}",
            folders.root.display()
        ))
    })?;
    let settings = tetera_api_system::settings(&folders.settings)?;
    // The calibration sets, and the ISP over them, whose nodes and workflows are installed
    // after the built-in extensions and before the packages, so that the engine has its nodes
    // (ADR-0039).
    let calibrations =
        tetera_store::calibration::open(&folders.calibration, settings.clone(), clock.clone())?;
    let isp = Arc::new(Isp::new(calibrations.clone()));
    let mut registrar = registrar(&builtins())?;
    let about = About::new(
        tetera_nodes_isp::EXTENSION,
        tetera_nodes_isp::NAME,
        version(),
    );
    let corrections = tetera_nodes_isp::register_with(isp.clone());
    registrar.install(&extension::from_fn(about, corrections))?;
    // M4's scans, each naming the calibration set its frames are taken under, and their
    // stitching, which develops each tile through it (docs/phases/m4.md). They register
    // nothing until P4.02 and P4.04.
    let about = About::new(tetera_wf_scan::EXTENSION, "Slide scans", version());
    let scans = tetera_wf_scan::register_with(calibrations.clone());
    registrar.install(&extension::from_fn(about, scans))?;
    let about = About::new(tetera_stitch::EXTENSION, "Stitching", version());
    let stitching = tetera_stitch::register_with(calibrations.clone());
    registrar.install(&extension::from_fn(about, stitching))?;
    // The packages installed, after the built-in extensions, and before the devices are made
    // and the engine takes the nodes (P2.09).
    let python = Arc::new(Python::new(
        &config.python,
        &folders.environments,
        clock.clone(),
    ));
    let extensions = tetera_ext_host::load(
        &config.extensions,
        &folders.extensions,
        &python,
        &mut registrar,
    )?;
    let compute = Arc::new(compute(&folders.kernels)?);
    tracing::info!(backend = %compute.kind(), why = compute.why(), "the compute backend");
    // Before the devices are made: a simulated camera takes the renderer there is as it is
    // made, and the CPU draws until one is installed (P1.22's notes).
    if let Some(gpu) = compute.cuda() {
        match tetera_sim_camera::gpu::install(gpu) {
            Ok(_) => tracing::info!(device = gpu.name(), "the simulator draws on the GPU"),
            Err(e) => tracing::warn!(error = %e, "the simulator draws on the CPU"),
        }
    }
    let (mut made, slots) = devices(&registrar, &config.devices, &*settings, &clock);
    let frame = framed(&mut made);
    // The ISP's steps correct the frames of the camera made, as it is set (ADR-0045).
    isp.attach(&made);
    let jobs = tetera_jobs::open(&folders.jobs, clock.clone())?;
    let store = tetera_store::open(&folders.datasets, clock.clone())?;
    let engine = Arc::new(Engine::new(registrar.nodes().clone(), compute.clone()));
    let camera = made.camera().ok().cloned();
    let acquisition = Arc::new(Acquisition::start(camera, engine.clone(), clock.clone())?);
    // The stock nodes' recipe, made for each preview's shape, with the ISP's steps in it: the
    // acquisition, a layer below them, takes it from here (ADR-0023, ADR-0039).
    let corrected = isp.clone();
    acquisition.set_preview_recipe(move |shape: &Shape| {
        let stock = tetera_nodes_stock::preview::recipe(
            shape.format,
            shape.size,
            shape.bin,
            shape.quality,
        )?;
        corrected.preview(stock, shape)
    });
    // The capture workflow takes its frames through the acquisition, so it is installed once
    // the acquisition has started, after the built-in extensions (P0.01's notes, wave 3). It
    // registers no node, as the engine has taken the registrar's by now.
    let about = About::new(
        tetera_wf_capture::EXTENSION,
        "The capture workflow",
        version(),
    );
    let capture = tetera_wf_capture::register_with(acquisition.clone());
    registrar.install(&extension::from_fn(about, capture))?;
    tracing::info!(
        extensions = registrar.extensions().len(),
        devices = registrar.devices().len(),
        nodes = registrar.nodes().len(),
        workflows = registrar.workflows().len(),
        "the extensions were installed"
    );
    let workflows = Arc::new(registrar.workflows().clone());
    let mut instrument =
        Instrument::new(store, settings, workflows, Arc::new(TracingLog)).with_devices(made);
    if let Some(frames) = acquisition.frames() {
        instrument = instrument.with_frames(frames);
    }
    let backend = Backend::new(compute.kind().to_string(), compute.why());
    let mut host = Host::builder(Arc::new(registrar), instrument, jobs, clock)
        .data_root(&folders.root)
        .backend(backend)
        .service(acquisition)
        .service(engine)
        .service(compute)
        .service(logs)
        .service(listening)
        .service(extensions)
        .service(python)
        .service(Arc::new(config.power.clone()))
        .service(calibrations)
        .service(isp);
    if let Some(frame) = frame {
        host = host.service(frame);
    }
    for slot in slots {
        host = host.slot(slot);
    }
    Ok(host.build())
}

/// Puts the stage among `made`, if there is one, in a frame: in its place, the stage counting
/// in a [`StageFrame`] of its own, which it gives for the host's services. The `stage` Thing
/// finds the frame there and sets it, so that the workflows, which drive the stage the
/// instrument is given, count from the origin and along the axes the Control tab shows
/// (P1.17's notes). The devices made after the stage were given the stage itself, so the
/// simulated camera images where the stage is.
fn framed(made: &mut Devices) -> Option<Arc<StageFrame>> {
    let stage = made.stage().ok()?.clone();
    let frame = Arc::new(StageFrame::new(stage));
    made.fit(Device::Stage(Arc::new(FramedStage::new(frame.clone()))));
    Some(frame)
}

/// Each API crate's Things for `host`, by crate, in the order they are served.
pub fn things(host: &Host) -> Vec<(&'static str, ThingSet)> {
    vec![
        ("tetera-api-core", tetera_api_core::things(host)),
        ("tetera-api-devices", tetera_api_devices::things(host)),
        ("tetera-api-media", tetera_api_media::things(host)),
        ("tetera-api-data", tetera_api_data::things(host)),
        ("tetera-api-system", tetera_api_system::things(host)),
        ("tetera-api-ext", tetera_api_ext::things(host)),
        ("tetera-api-sim", tetera_api_sim::things(host)),
    ]
}

/// The HTTP options the server is built with, which its OpenAPI document is made with too:
/// so the document's paths are the ones served, under [`API_PREFIX`].
pub fn http_options() -> HttpOptions {
    HttpOptions {
        api_prefix: API_PREFIX.to_owned(),
        api_title: API_TITLE.to_owned(),
        api_version: env!("CARGO_PKG_VERSION").to_owned(),
        ..HttpOptions::default()
    }
}

/// A teta-wot server of `sets`, each a crate's, their Things and routes under
/// [`API_PREFIX`], with who may call them as `network` says; and of `app`'s routes, if it is
/// given, at the root: a Thing's name that two crates give is refused, naming both.
pub fn server(
    sets: Vec<(&'static str, ThingSet)>,
    app: Option<WebRoot>,
    network: &Network,
) -> Result<ThingServer> {
    let mut given: BTreeMap<String, &str> = BTreeMap::new();
    for (by, set) in &sets {
        for name in set.names() {
            if let Some(first) = given.insert(name.to_owned(), by) {
                return Err(Error::internal(format!(
                    "the Thing `{name}` is given by both {first} and {by}"
                )));
            }
        }
    }
    let options = http_options();
    let mut builder = ThingServer::builder()
        .api_prefix(options.api_prefix)
        .api_info(options.api_title, options.api_version);
    for (_, set) in sets {
        builder = set.add_to(builder);
    }
    builder = network.secure(builder);
    if let Some(app) = app {
        builder = builder.merge(web::routes(app));
    }
    (builder.build()).map_err(|e| Error::internal(format!("the server won't build: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tetera_api_core::names;
    use tetera_ext_api::core::{Cancel, ManualClock, StagePos, SystemClock, Um};
    use tetera_ext_api::data::DatasetKind;
    use tetera_ext_api::devices::{DeviceDescriptor, DeviceProvider};
    use tetera_ext_api::hal::Stage;
    use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
    use tetera_ext_api::serde_json::json;
    use tetera_ext_api::ui::{MemorySettings, Settings, SettingsSchema};
    use tetera_sim_stage::VirtualStage;

    /// How long a test waits for what it expects, in real time, before it fails: a safety
    /// net, never a measure.
    const NET: Duration = Duration::from_secs(10);

    /// A folder of its own in the system's, made empty, and removed when it drops.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("tetera-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at(x: f64, y: f64, z: f64) -> StagePos {
        StagePos::new(Um(x), Um(y), Um(z))
    }

    #[track_caller]
    fn near(got: StagePos, want: StagePos) {
        let close = |a: Um, b: Um| (a.0 - b.0).abs() < 1e-6;
        assert!(
            close(got.x, want.x) && close(got.y, want.y) && close(got.z, want.z),
            "{got:?} isn't {want:?}"
        );
    }

    #[test]
    fn the_stage_the_workflows_drive_counts_from_the_origin_the_stage_thing_sets() {
        let scratch = Scratch::new("assembly-frame");
        let mut config =
            Config::from_toml("[devices]\nstage = \"sim-stage\"\n", &scratch.0).unwrap();
        config.data.root = scratch.0.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let host = host_with(
            &config,
            &config.folders(),
            Arc::new(SystemClock::new()),
            Arc::new(Logs::new(None)),
            Arc::new(Listening::new()),
            |_| Compute::cpu_only(),
        )
        .unwrap();
        let frame = (host.services().get::<StageFrame>()).expect("the stage's frame, a service");
        // The stage the instrument is given, which the workflows drive, and the stage itself.
        let stage = host.devices().stage().unwrap().clone();
        let own = (stage
            .as_any()
            .and_then(|any| any.downcast_ref::<VirtualStage>()))
        .expect("the simulated stage, as its own type");
        let things = vec![("tetera-api-devices", tetera_api_devices::things(&host))];
        let server = server(things, None, &Network::default()).unwrap();
        runtime.block_on(async {
            let things = server.runtime();
            things.start().await.unwrap();
            let thing = things.thing("stage").expect("the stage Thing");
            for (action, input) in [
                ("move_absolute", json!({"x": 500.0, "y": 400.0})),
                ("set_zero_position", json!(null)),
            ] {
                let invocation = thing.action(action).unwrap().invoke(input).unwrap();
                let status = tokio::time::timeout(NET, invocation.wait()).await.unwrap();
                assert_eq!(
                    status.as_str(),
                    "completed",
                    "{action}: {:?}",
                    invocation.error()
                );
            }
            things.stop().await;
        });
        near(frame.origin(), at(500.0, 400.0, 0.0));
        near(own.reading().unwrap().position, at(500.0, 400.0, 0.0));
        near(stage.reading().unwrap().position, at(0.0, 0.0, 0.0));
        // A move the workflows make is in the frame too.
        stage.move_to(at(-100.0, 0.0, 0.0), None).unwrap();
        near(
            stage.wait(NET, &Cancel::new()).unwrap().position,
            at(-100.0, 0.0, 0.0),
        );
        near(own.reading().unwrap().position, at(400.0, 400.0, 0.0));
        // All drop in the reverse of the order they came, the folder last.
    }

    #[test]
    fn the_capture_workflow_is_installed_once_the_acquisition_has_started() {
        let scratch = Scratch::new("assembly-capture");
        let mut config = Config::from_toml("", &scratch.0).unwrap();
        config.data.root = scratch.0.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let host = host_with(
            &config,
            &config.folders(),
            Arc::new(SystemClock::new()),
            Arc::new(Logs::new(None)),
            Arc::new(Listening::new()),
            |_| Compute::cpu_only(),
        )
        .unwrap();
        let registrar = host.registrar();
        // After every built-in extension, the samples too when the server has them, the
        // ISP's, the scans' and the stitching's.
        let installed = registrar.extensions();
        let last = installed.last().expect("the extensions installed");
        assert_eq!(last.id, tetera_wf_capture::EXTENSION);
        assert_eq!(installed.len(), builtins().len() + 4);
        let over_the_sets: Vec<_> = (installed[builtins().len()..][..3].iter())
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(
            over_the_sets,
            [
                tetera_nodes_isp::EXTENSION,
                tetera_wf_scan::EXTENSION,
                tetera_stitch::EXTENSION,
            ]
        );
        let capture = (registrar.workflows().get(tetera_wf_capture::ID))
            .expect("the workflow `capture`, with no camera to capture with");
        assert_eq!(capture.by, tetera_wf_capture::EXTENSION);
    }

    #[test]
    fn with_no_stage_there_is_no_frame() {
        assert!(framed(&mut Devices::new()).is_none());
    }

    #[test]
    fn every_builtin_installs_and_their_ids_are_distinct() {
        let builtins = builtins();
        let registrar = registrar(&builtins).unwrap();
        let ids: Vec<_> = (registrar.extensions().iter())
            .map(|a| a.id.clone())
            .collect();
        let named: Vec<_> = builtins.iter().map(|b| b.id.to_owned()).collect();
        assert_eq!(ids, named);
        assert_eq!(
            &named[..12],
            [
                "tetera.sim-stage",
                "tetera.sim-camera",
                "tetera.grbl",
                "tetera.pylon",
                "tetera.vimba",
                "tetera.tucsen",
                "tetera.pipeline",
                "tetera.nodes-stock",
                "tetera.wf-autofocus",
                "tetera.wf-calibration",
                "tetera.wf-stage",
                "tetera.wf-sequence",
            ]
        );
        assert_eq!(named.len(), if cfg!(feature = "samples") { 14 } else { 12 });
    }

    /// Runs `check` on the host the server assembles from the configuration `toml`, its data
    /// root a scratch folder named for `name`, inside a runtime, as `serve` builds it.
    fn on_a_host(name: &str, toml: &str, check: impl FnOnce(&Host, &Config)) {
        let scratch = Scratch::new(name);
        let mut config = Config::from_toml(toml, &scratch.0).unwrap();
        config.data.root = scratch.0.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let host = host_with(
            &config,
            &config.folders(),
            Arc::new(SystemClock::new()),
            Arc::new(Logs::new(None)),
            Arc::new(Listening::new()),
            |_| Compute::cpu_only(),
        )
        .unwrap();
        check(&host, &config);
    }

    #[test]
    fn the_calibration_sets_and_the_isp_over_them_are_among_the_hosts_services() {
        on_a_host("assembly-isp", "", |host, config| {
            let services = host.services();
            let sets = services.get::<tetera_store::calibration::Calibrations>();
            let sets = sets.expect("the calibration sets");
            assert_eq!(sets.folder(), config.folders().calibration);
            let isp = services.get::<Isp>().expect("the ISP");
            assert!(Arc::ptr_eq(isp.calibrations(), &sets), "over the same sets");
            let installed = host.registrar().extensions();
            let at = installed
                .iter()
                .position(|a| a.id == tetera_nodes_isp::EXTENSION);
            assert_eq!(at, Some(builtins().len()), "after the built-in extensions");
            assert!(!isp.is_attached(), "with no camera to attach to");
        });
        let simulated = "[devices]\nstage = \"sim-stage\"\ncamera = \"sim-camera\"\n";
        on_a_host("assembly-isp-attached", simulated, |host, _| {
            let isp = host.services().get::<Isp>().expect("the ISP");
            assert!(isp.is_attached(), "to the camera made");
            let now = isp.now().expect("the camera as it is set");
            assert_eq!(now.setup.camera, "Tetera simulated camera");
        });
    }

    #[test]
    fn the_packages_and_python_are_among_the_hosts_services() {
        on_a_host("assembly-packages", "", |host, config| {
            let services = host.services();
            let extensions = services.get::<tetera_ext_host::Extensions>();
            assert_eq!(extensions.expect("the packages").installed(), 0);
            let python = services.get::<Python>().expect("Python");
            assert_eq!(python.environments(), config.folders().environments);
            let power = services.get::<tetera_api_system::PowerSettings>();
            assert_eq!(*power.expect("[power]"), config.power);
        });
    }

    #[test]
    fn each_crate_serves_the_things_named_for_it_in_the_order_names_gives_them() {
        let simulated = "[devices]\nstage = \"sim-stage\"\ncamera = \"sim-camera\"\n";
        on_a_host("assembly-things", simulated, |host, _| {
            let mut served = Vec::new();
            for (by, set) in things(host) {
                for name in set.names() {
                    // A workflow's Thing has a name no crate gives.
                    if let Some(given) = names::given_by(name) {
                        assert_eq!(given, by, "{name}");
                        served.push(name.to_owned());
                    }
                }
            }
            // On the simulator, every one but the devices it has none of.
            let expected: Vec<_> = (names::GIVEN.iter())
                .map(|g| g.name)
                .filter(|n| ![names::ILLUMINATION, names::OBJECTIVE].contains(n))
                .collect();
            assert_eq!(served, expected);
        });
    }

    #[test]
    fn the_pipelines_glue_nodes_are_installed_as_its_extension() {
        let registrar = registrar(&builtins()).unwrap();
        for id in ["tetera.crop", "tetera.statistics"] {
            let node = registrar.nodes().find(id, None).unwrap();
            let version = node.descriptor().version.clone();
            let registered = registrar.nodes().get(id, &version).unwrap();
            assert_eq!(registered.by, "tetera.pipeline", "{id}");
        }
    }

    #[test]
    fn a_builtin_refused_stops_the_assembly_naming_it() {
        fn twice(r: &mut Registrar) -> Result<()> {
            let mut card = tetera_ext_api::data::CardType::standard(DatasetKind::Capture);
            card.name = "tetera.twice".into();
            r.card_type(card)
        }
        let both = [
            Builtin {
                id: "tetera.first",
                name: "First",
                register: twice,
            },
            Builtin {
                id: "tetera.second",
                name: "Second",
                register: twice,
            },
        ];
        let e = registrar(&both).unwrap_err();
        assert!(e.message().contains("`tetera.second` is refused"), "{e}");
    }

    /// A provider of fake stages, as `sim-stage` will be, that counts what it makes.
    struct Stages {
        descriptor: DeviceDescriptor,
        settings: Settings,
        made: AtomicUsize,
    }

    impl Stages {
        fn new(kind: &str, role: Role) -> Arc<Self> {
            let schema = SettingsSchema::new(1, json!({"type": "object"}), json!({})).unwrap();
            Arc::new(Self {
                descriptor: DeviceDescriptor::new(kind, role, "Fake", schema.clone())
                    .blurb("A device for the assembly's tests."),
                settings: Settings::new(schema),
                made: AtomicUsize::new(0),
            })
        }
    }

    impl DeviceProvider for Stages {
        fn descriptor(&self) -> &DeviceDescriptor {
            &self.descriptor
        }

        fn settings(&self) -> &Settings {
            &self.settings
        }

        fn create(&self, setup: &Setup) -> Result<Device> {
            self.made.fetch_add(1, Ordering::SeqCst);
            let stage = FakeStage::new(setup.clock.clone(), Pace::Timed);
            Ok(Device::Stage(Arc::new(stage)))
        }
    }

    /// A registrar with `stages` installed, as an extension of its own.
    fn with(stages: &Arc<Stages>) -> Registrar {
        let mut registrar = Registrar::new();
        let provider = stages.clone();
        let about = About::new("org.example.stages", "Stages", Version::new(0, 1, 0));
        let extension = extension::from_fn(about, move |r| r.device(provider.clone()));
        registrar.install(&extension).unwrap();
        registrar
    }

    #[test]
    fn the_devices_named_are_made_and_the_rest_left_empty_saying_why() {
        let stage = Stages::new("fake-stage", Role::Stage);
        let registrar = with(&stage);
        let kinds = config::Devices {
            stage: Some("fake-stage".to_owned()),
            camera: Some("no-such-camera".to_owned()),
            ..config::Devices::default()
        };
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let (made, slots) = devices(&registrar, &kinds, &MemorySettings::new(), &clock);
        assert_eq!(made.roles(), [Role::Stage]);
        assert_eq!(stage.made.load(Ordering::SeqCst), 1);
        assert_eq!(
            slots,
            [
                Slot::made(Role::Stage, "fake-stage"),
                Slot::missing(
                    Role::Camera,
                    "no-such-camera",
                    "no device `no-such-camera` is registered"
                ),
            ]
        );
    }

    #[test]
    fn a_device_named_for_another_role_is_refused_and_not_made() {
        let stage = Stages::new("fake-stage", Role::Stage);
        let registrar = with(&stage);
        let kinds = config::Devices {
            camera: Some("fake-stage".to_owned()),
            ..config::Devices::default()
        };
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let (made, slots) = devices(&registrar, &kinds, &MemorySettings::new(), &clock);
        assert!(made.roles().is_empty());
        assert_eq!(stage.made.load(Ordering::SeqCst), 0);
        assert_eq!(
            slots[0].missing.as_deref(),
            Some("`fake-stage` is a stage, not a camera")
        );
    }

    #[test]
    fn a_device_whose_settings_wont_read_is_left_out() {
        let stage = Stages::new("fake-stage", Role::Stage);
        let registrar = with(&stage);
        let settings = MemorySettings::new();
        let owner = stage.descriptor.owner().unwrap();
        // Kept at a version the provider has no migration from.
        let stored = tetera_ext_api::ui::Stored::new(9, json!({})).unwrap();
        settings.save(&owner, stored).unwrap();
        let kinds = config::Devices {
            stage: Some("fake-stage".to_owned()),
            ..config::Devices::default()
        };
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let (made, slots) = devices(&registrar, &kinds, &settings, &clock);
        assert!(made.roles().is_empty());
        assert_eq!(stage.made.load(Ordering::SeqCst), 0);
        assert!(!slots[0].is_made(), "{slots:?}");
    }

    #[derive(teta_wot::Thing)]
    struct Probe {
        #[property(default = 1)]
        level: teta_wot::Prop<i64>,
    }

    #[test]
    fn a_things_name_two_crates_give_is_refused_naming_both() {
        let sets = vec![
            (
                "tetera-api-devices",
                ThingSet::new().thing("camera", Probe::default()),
            ),
            (
                "tetera-api-sim",
                ThingSet::new().thing("camera", Probe::default()),
            ),
        ];
        let e = server(sets, None, &Network::default()).unwrap_err();
        assert_eq!(
            e.message(),
            "the Thing `camera` is given by both tetera-api-devices and tetera-api-sim"
        );
    }
}
