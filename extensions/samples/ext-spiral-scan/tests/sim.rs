//! `spiral_scan` on the simulator, as the server runs it: the simulated stage and camera at
//! their defaults, on the system's clock, the camera streaming into an acquisition for the
//! live image; run as a job, and through its Thing, served as the server serves it. Each
//! test waits for what it looks for, never for a time, and asserts no time taken.

mod common;

use common::{SAFETY, installed, output, points, read, values};
use ext_spiral_scan::{CARD, ID};
use std::sync::Arc;
use teta_wot::prelude::ThingServer;
use tetera_acquire::Acquisition;
use tetera_api_core::{API_PREFIX, Host};
use tetera_compute::Compute;
use tetera_ext_api::core::{Cancel, Clock, Id, StagePos, SystemClock};
use tetera_ext_api::data::{
    DatasetKind, DatasetState, MemoryStore, Place, Project, Store, card_for,
};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{Job, JobId, JobService, JobState};
use tetera_ext_api::prelude::Registrar;
use tetera_ext_api::serde_json::{Value, json};
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::fake::MemoryLog;
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_pipeline::Engine;
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};
use tetera_sim_stage::{VirtualStage, VirtualStageConfig};

/// The simulator on the system's clock, as the server makes it for `sim-stage` and
/// `sim-camera`: the stage and the camera at their defaults, the camera streaming into an
/// acquisition; the sample installed; a store, settings and a log in memory; and jobs.
struct Sim {
    clock: Arc<dyn Clock>,
    stage: Arc<VirtualStage>,
    camera: Arc<VirtualCamera>,
    /// The live image's: the camera streams for as long as it lasts.
    acquisition: Arc<Acquisition>,
    registrar: Registrar,
    store: Arc<MemoryStore>,
    project: Id<Project>,
    jobs: Arc<FakeJobService>,
    instrument: Instrument,
}

impl Sim {
    fn new() -> Sim {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
        let stage = VirtualStage::new(clock.clone(), VirtualStageConfig::default()).unwrap();
        let stage = Arc::new(stage);
        let settings = SimCameraSettings::default();
        let camera = VirtualCamera::new(clock.clone(), Rig::stage(stage.clone()), &settings);
        let camera = Arc::new(camera.unwrap());
        // An engine of no nodes, on the CPU: no preview recipe runs in these tests.
        let compute = Arc::new(Compute::cpu_only().unwrap());
        let engine = Arc::new(Engine::new(Registrar::new().nodes().clone(), compute));
        let acquisition = Acquisition::start(Some(camera.clone()), engine, clock.clone());
        let acquisition = Arc::new(acquisition.unwrap());
        assert!(camera.is_streaming(), "{:?}", acquisition.stream_error());
        let registrar = installed();
        let store = Arc::new(MemoryStore::new(clock.clone()));
        let project = store.ensure_project("Bench").unwrap().id;
        let devices = Devices::new()
            .with(Device::Stage(stage.clone()))
            .with(Device::Camera(camera.clone()));
        let instrument = Instrument::new(
            store.clone(),
            Arc::new(MemorySettings::new()),
            Arc::new(registrar.workflows().clone()),
            Arc::new(MemoryLog::new()),
        )
        .with_devices(devices)
        .with_frames(acquisition.frames().unwrap());
        Sim {
            jobs: Arc::new(FakeJobService::new(clock.clone())),
            clock,
            stage,
            camera,
            acquisition,
            registrar,
            store,
            project,
            instrument,
        }
    }

    /// Submits a run of `spiral_scan` with `settings`.
    fn submit(&self, settings: Value) -> Job {
        let request = Request::new(ID, self.project, "test").with_settings(values(settings));
        run::submit(&*self.jobs, &self.instrument, request).unwrap()
    }

    /// The job `id`, once it has ended: a panic if it hasn't in [`SAFETY`].
    fn wait(&self, id: JobId) -> Job {
        match self.jobs.wait(id, SAFETY, &Cancel::new()) {
            Ok(job) => job,
            Err(e) => panic!("job {id} didn't end: {e}"),
        }
    }

    /// Where the stage is, once it is still.
    fn here(&self) -> StagePos {
        self.stage.wait(SAFETY, &Cancel::new()).unwrap().position
    }

    /// The server's Things for this simulator, the sample's workflow among them; its host;
    /// and the acquisition, which keeps the camera streaming while it is kept.
    fn served(self) -> (ThingServer, Host, Arc<Acquisition>) {
        let jobs: Arc<dyn JobService> = self.jobs.clone();
        let registrar = Arc::new(self.registrar);
        let host = Host::builder(registrar, self.instrument, jobs, self.clock).build();
        let set = tetera_api_core::things(&host);
        let server = set.add_to(ThingServer::builder().api_prefix(API_PREFIX));
        (server.build().unwrap(), host, self.acquisition)
    }
}

#[test]
fn on_the_defaults_it_takes_its_frames_from_the_live_stream_along_the_spiral_and_goes_back() {
    let sim = Sim::new();
    let centre = sim.here();
    let job = sim.submit(json!({}));
    let job = sim.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{:?}", job.error);
    let took = output(&job);
    assert_eq!((took.frames, took.centre), (10, centre));

    let (dataset, _, frames) = read(&*sim.store, took.dataset);
    assert_eq!(
        (dataset.kind, dataset.state),
        (DatasetKind::Scan, DatasetState::Complete)
    );
    assert_eq!((dataset.frames, dataset.planned), (10, Some(10)));
    let layout = (sim.camera.capabilities())
        .layout(&sim.camera.config())
        .unwrap();
    let shape = dataset.shape.unwrap();
    assert_eq!((shape.width, shape.height), (layout.width, layout.height));
    // Each frame where the spiral puts it, to the stage's step.
    let step = sim.stage.capabilities().resolution.um();
    let expected = points(centre, 250.0, 10);
    for (index, (frame, at)) in (0_u32..).zip(frames.iter().zip(&expected)) {
        assert_eq!(frame.record.place, Place::site(index));
        let stage = frame.record.stage.unwrap();
        assert!(
            stage.distance(at).um() <= step + 1e-6,
            "{index}: {stage:?}, not {at:?}"
        );
    }
    // Each frame exposed after the one before it: none twice.
    for (index, pair) in (1..).zip(frames.windows(2)) {
        let (first, next) = (&pair[0].meta, &pair[1].meta);
        let later = next.exposure_start.mono > first.exposure_start.mono;
        assert!(
            later,
            "frame {index} wasn't exposed after the one before it"
        );
    }
    assert!(
        sim.here().distance(&centre).um() <= step + 1e-6,
        "back in the middle"
    );
    // The Gallery shows it with the sample's card.
    let card_types: Vec<_> = (sim.registrar.card_types().iter())
        .map(|(_, registered)| registered.item.clone())
        .collect();
    assert_eq!(card_for(&card_types, &dataset).card_type, CARD);
}

#[tokio::test(flavor = "multi_thread")]
async fn served_as_a_thing_its_settings_are_properties_and_run_scans_on_the_simulator() {
    let (server, host, _streaming) = Sim::new().served();
    let runtime = server.runtime();
    runtime.start().await.unwrap();
    let thing = runtime.thing(ID).unwrap();
    let read = async |property: &str| thing.property(property).unwrap().read().await.unwrap();
    assert_eq!(read("frames").await, json!(10));
    assert_eq!(read("spacing").await, json!(250.0));
    assert_eq!(read("name").await, json!(""));
    let panel = read("settings_ui").await;
    assert_eq!(panel["elements"][3]["action"], "run", "{panel}");
    // A setting kept, and one given for one run alone.
    let frames = thing.property("frames").unwrap();
    frames.write(json!(3)).await.unwrap();
    let run = thing.action("run").unwrap();
    let given = json!({ "settings": { "name": "Through its Thing" } });
    let invocation = run.invoke(given).unwrap();
    let status = tokio::time::timeout(SAFETY, invocation.wait())
        .await
        .unwrap();
    assert_eq!(status.as_str(), "completed", "{:?}", invocation.error());
    let job = invocation.output().unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["spec"]["kind"], ID);
    assert_eq!(job["result"]["summary"], "Took 3 frames along a spiral");
    let dataset =
        tetera_ext_api::serde_json::from_value(job["result"]["output"]["dataset"].clone());
    let dataset = host.store().get(dataset.unwrap()).unwrap();
    assert_eq!(
        (dataset.frames, dataset.name.as_str()),
        (3, "Through its Thing")
    );
    assert_eq!(read("name").await, json!(""), "kept as it was");
    runtime.stop().await;
}
