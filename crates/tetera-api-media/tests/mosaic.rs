//! The live mosaics' routes (P4.05), `mosaics/{dataset}` and `mosaics/{dataset}/tiles`, served
//! in process by teta-wot's server on a port the system picks, under the API's prefix, as
//! `things` serves them: on an instrument with no camera, and on one with the fake camera and
//! its acquisition; over the fakes' in-memory store, a scan written to it a frame at a time by
//! the test, as a scan's workflow writes one; read through P1.16's client.

mod common;

use common::jpeg_size;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use teta_wot::prelude::ThingServer;
use teta_wot::server::ServeError;
use tetera_acquire::{Acquisition, Shape};
use tetera_api_core::{API_PREFIX, Host};
use tetera_api_media::mosaic::{FRAMES, LONGEST, Outline};
use tetera_client::Client;
use tetera_compute::Compute;
use tetera_ext_api::Registrar;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::geometry::{Micrometres, Pixels};
use tetera_ext_api::core::{
    Affine2, Clock, Frame, FrameLayout, FramePool, Id, PixelFormat, PointPx, StagePos, Um,
};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{
    Dataset, DatasetKind, DatasetSpec, DatasetWriter, FrameRecord, FrameShape, Place, Store,
};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::job::FakeJobService;
use tetera_ext_api::semver::Version;
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Instrument, Workflow};
use tetera_pipeline::Engine;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// How long a test waits for what it expects before it fails: a net, never a measure.
const NET: Duration = Duration::from_secs(30);

/// The frames' size: 320 × 240.
const TILE: (u32, u32) = (320, 240);

/// The camera's pixel, µm.
const PIXEL: f64 = 0.25;

/// The camera–stage mapping: the stage's move that moves the image's content by a pixel, the
/// camera square on its mount.
fn mapping() -> Affine2<Pixels, Micrometres> {
    Affine2::new(-PIXEL, 0.0, 0.0, 0.0, -PIXEL, 0.0)
}

/// An engine of the stock nodes, on the CPU, as the server's is without a GPU.
fn engine() -> Arc<Engine> {
    let mut registrar = Registrar::new();
    let about = About::new("tetera.test", "The media tests", Version::new(1, 0, 0));
    let install = extension::from_fn(about, tetera_nodes_stock::register);
    registrar.install(&install).unwrap();
    let compute = Arc::new(Compute::cpu_only().unwrap());
    Arc::new(Engine::new(registrar.nodes().clone(), compute))
}

/// `things`, served for an instrument of the fakes, with the fake camera and its acquisition
/// or with no device at all.
struct Served {
    fakes: FakeInstrument,
    names: Vec<String>,
    client: Client,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<Result<(), ServeError>>>,
}

impl Served {
    async fn start(camera: bool) -> Served {
        let fakes = FakeInstrument::new();
        let time: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
        let jobs = Arc::new(FakeJobService::new(time.clone()));
        let registrar = Arc::new(Registrar::new());
        let host = if camera {
            let acquisition =
                Acquisition::start(Some(fakes.camera.clone()), engine(), time.clone());
            let acquisition = Arc::new(acquisition.unwrap());
            acquisition.set_preview_recipe(|shape: &Shape| {
                tetera_nodes_stock::preview::recipe(
                    shape.format,
                    shape.size,
                    shape.bin,
                    shape.quality,
                )
            });
            Host::builder(registrar, fakes.instrument(), jobs, time).service(acquisition)
        } else {
            let none: Arc<Vec<Arc<dyn Workflow>>> = Arc::new(Vec::new());
            let bare = Instrument::new(
                fakes.store.clone(),
                fakes.settings.clone(),
                none,
                fakes.log.clone(),
            );
            Host::builder(registrar, bare, jobs, time)
        };
        let host = host.build();
        assert_eq!(host.devices().camera().is_ok(), camera);
        let set = tetera_api_media::things(&host);
        let names = set.names().iter().map(|n| n.to_string()).collect();
        let server = (set.add_to(ThingServer::builder().api_prefix(API_PREFIX)))
            .build()
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at: SocketAddr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        Served {
            fakes,
            names,
            client: Client::at(at),
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(serving) = self.serving.take() {
            let stopped = tokio::time::timeout(NET, serving).await;
            stopped.expect("the server stopped").unwrap().unwrap();
        }
    }

    /// A scan begun in the fakes' store, taken with the camera–stage mapping.
    fn scan(&self) -> Box<dyn DatasetWriter> {
        let shape = FrameShape::new(PixelFormat::Rgb8, TILE.0, TILE.1).unwrap();
        let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
        spec.camera_to_stage = Some(mapping());
        self.fakes.store.begin(self.fakes.project, spec).unwrap()
    }
}

/// A frame of `TILE`, its grey `value`, with a darker square at its middle.
fn frame(value: u8) -> Frame {
    let layout = FrameLayout::new(PixelFormat::Rgb8, TILE.0, TILE.1).unwrap();
    let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
    let mut frame = pool.take().unwrap();
    for (y, line) in frame.data_mut().chunks_mut(layout.stride).enumerate() {
        for (x, byte) in line[..TILE.0 as usize * 3].iter_mut().enumerate() {
            let x = x / 3;
            let middle = (140..180).contains(&x) && (100..140).contains(&y);
            *byte = if middle { value / 2 } else { value };
        }
    }
    frame.freeze()
}

/// Writes a frame at site `index`, the stage where it takes the slide at `at` pixels.
fn write(writer: &mut Box<dyn DatasetWriter>, index: u32, at: PointPx) -> u64 {
    let m = mapping();
    let stage = StagePos::new(Um(1_000.0 - m.xx * at.x), Um(800.0 - m.yy * at.y), Um(0.0));
    let record = FrameRecord {
        stage: Some(stage),
        place: Place {
            site: Some(Site {
                index,
                column: None,
                row: None,
            }),
            ..Place::default()
        },
        ..FrameRecord::default()
    };
    writer
        .write(&frame(100 + 20 * index as u8), record)
        .unwrap()
}

/// `reference` refused as not found: what it said.
async fn not_found(client: &Client, reference: &str) -> String {
    let refused = client.get(reference).await.unwrap_err();
    assert_eq!(refused.status(), Some(404), "{reference}: {refused}");
    refused.message().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scans_mosaic_grows_at_the_route_each_frame_where_its_stage_puts_it_with_no_camera() {
    let served = Served::start(false).await;
    assert!(served.names.is_empty(), "{:?}", served.names);
    let client = &served.client;
    let mut scan = served.scan();
    let id = scan.id();
    for reference in [format!("mosaics/{id}"), format!("mosaics/{id}/tiles")] {
        let said = not_found(client, &reference).await;
        assert!(said.contains("no frame drawn yet"), "{said}");
    }
    // A 2 × 2 grid, 35 % apart, in a snake.
    let step = (208.0, 156.0);
    let places = [
        PointPx::new(0.0, 0.0),
        PointPx::new(step.0, 0.0),
        PointPx::new(step.0, step.1),
        PointPx::new(0.0, step.1),
    ];
    for (k, at) in places.iter().enumerate() {
        let frame = write(&mut scan, k as u32, *at);
        // Fetched as soon as the frame is written, it holds it: no cache, no wait.
        let answer = client.get(&format!("mosaics/{id}")).await.unwrap();
        assert_eq!(answer.header("content-type"), Some("image/jpeg"));
        assert_eq!(answer.header("cache-control"), Some("no-store"));
        assert_eq!(answer.header("x-content-type-options"), Some("nosniff"));
        let frames = (frame + 1).to_string();
        assert_eq!(answer.header(FRAMES), Some(frames.as_str()));
        let tiles = client.get(&format!("mosaics/{id}/tiles")).await.unwrap();
        assert_eq!(tiles.header("cache-control"), Some("no-store"));
        assert_eq!(tiles.header(FRAMES), Some(frames.as_str()));
        let outline: Outline = tiles.json().unwrap();
        assert_eq!(outline.dataset, id);
        assert_eq!(outline.frames, frame + 1);
        assert_eq!(jpeg_size(answer.bytes()), (outline.width, outline.height));
        assert!(outline.width.max(outline.height) <= LONGEST);
        // Each tile inside the mosaic, its size floored to whole pixels (microscope's).
        for tile in &outline.tiles {
            let (w, h) = (f64::from(tile.width), f64::from(tile.height));
            let inside = tile.x >= 0.0 && tile.y >= 0.0;
            let inside = inside && tile.x + w < f64::from(outline.width) + 1.0;
            let inside = inside && tile.y + h < f64::from(outline.height) + 1.0;
            assert!(inside, "{outline:?}");
        }
        assert_eq!(outline.scale, 1.0, "within the longest side");
        let at: Vec<(u64, f64, f64)> = (outline.tiles.iter())
            .map(|t| (t.frame, t.x, t.y))
            .collect();
        let least = (
            places[..=k]
                .iter()
                .map(|p| p.x)
                .fold(f64::INFINITY, f64::min),
            places[..=k]
                .iter()
                .map(|p| p.y)
                .fold(f64::INFINITY, f64::min),
        );
        let expected: Vec<(u64, f64, f64)> = (places[..=k].iter().enumerate())
            .map(|(j, p)| (j as u64, p.x - least.0, p.y - least.1))
            .collect();
        assert_eq!(at.len(), expected.len());
        for (got, want) in at.iter().zip(&expected) {
            assert_eq!(got.0, want.0);
            assert!(
                (got.1 - want.1).abs() < 1e-6 && (got.2 - want.2).abs() < 1e-6,
                "{at:?}"
            );
        }
        assert!(!outline.finished);
    }
    let outline: Outline = client
        .get_json(&format!("mosaics/{id}/tiles"))
        .await
        .unwrap();
    assert_eq!(
        (outline.width, outline.height),
        (208 + TILE.0, 156 + TILE.1)
    );
    scan.finish().unwrap();
    let outline: Outline = client
        .get_json(&format!("mosaics/{id}/tiles"))
        .await
        .unwrap();
    assert!(outline.finished);
    assert_eq!(outline.frames, 4);
    served.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_a_camera_or_without_the_routes_are_served_and_say_what_has_no_mosaic() {
    for camera in [true, false] {
        let served = Served::start(camera).await;
        let expected: &[&str] = if camera { &["preview"] } else { &[] };
        assert_eq!(served.names, expected);
        let client = &served.client;
        // Not a scan, not a dataset, and not an ID.
        let project = served.fakes.project;
        let capture = DatasetSpec::new("snap", DatasetKind::Capture);
        let capture = served.fakes.store.begin(project, capture).unwrap();
        let said = not_found(client, &format!("mosaics/{}", capture.id())).await;
        assert!(said.contains("is a capture, not a scan"), "{said}");
        let nowhere: Id<Dataset> = Id::new();
        let said = not_found(client, &format!("mosaics/{nowhere}/tiles")).await;
        assert!(said.contains(&nowhere.to_string()), "{said}");
        let said = not_found(client, "mosaics/not-an-id").await;
        assert!(said.contains("there's no dataset `not-an-id`"), "{said}");
        // A scan's, all the same.
        let mut scan = served.scan();
        write(&mut scan, 0, PointPx::ORIGIN);
        let answer = client.get(&format!("mosaics/{}", scan.id())).await.unwrap();
        assert_eq!(jpeg_size(answer.bytes()), TILE, "camera {camera}");
        served.stop().await;
    }
}
